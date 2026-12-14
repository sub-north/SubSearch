//! Local spatial bookmarks. Geometry is in logical units about the centre of
//! the viewport. No renderer or network object is ever kept with a saved site.
use crate::store::{library_url, write_data};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    ops::{Add, Mul, Sub},
    path::Path,
};

#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
    fn valid(self) -> bool {
        self.x.abs() <= 1e6 && self.y.abs() <= 1e6
    }
}
impl Add for Point {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self::new(self.x + b.x, self.y + b.y)
    }
}
impl Sub for Point {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self::new(self.x - b.x, self.y - b.y)
    }
}
impl Mul<f32> for Point {
    type Output = Self;
    fn mul(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s)
    }
}
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Camera {
    pub centre: Point,
    pub zoom: f32,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            centre: Point::default(),
            zoom: 1.,
        }
    }
}
impl Camera {
    pub fn world(self, screen: Point) -> Point {
        self.centre + screen * (1. / self.zoom)
    }
    pub fn screen(self, world: Point) -> Point {
        (world - self.centre) * self.zoom
    }
    pub fn zoom_at(&mut self, p: Point, factor: f32) {
        let before = self.world(p);
        self.zoom = (self.zoom * factor).clamp(0.45, 2.);
        self.centre = self.centre + (before - self.world(p));
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Card {
    pub url: String,
    pub title: String,
    pub icon: String,
    pub at: Point,
    pub pinned: bool,
    pub group: Option<u32>,
    pub manual: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Group {
    pub id: u32,
    pub name: String,
    pub closed: bool,
    auto: bool,
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub items: Vec<Card>,
    pub groups: Vec<Group>,
    pub camera: Camera,
}

/// Cards store canonical HTTP(S) URLs. Keep the trailing slash to make
/// prefix checks exact across subdomains, schemes and non-default ports.
#[derive(Clone, PartialEq, Eq)]
pub struct IconSite(String);

impl IconSite {
    pub fn new(url: &url::Url) -> Self {
        Self(format!("{}/", url.origin().ascii_serialization()))
    }
    pub fn contains(&self, card: &Card) -> bool {
        card.url.starts_with(&self.0)
    }
}

fn category(raw: &str) -> Option<&'static str> {
    let site = url::Url::parse(raw).ok()?;
    let h = site.host_str()?;
    for (name, sites) in [
        (
            "Development",
            "github.com gitlab.com docs.rs crates.io rust-lang.org stackoverflow.com npmjs.com developer.mozilla.org",
        ),
        (
            "Games",
            "steampowered.com steamcommunity.com gog.com itch.io epicgames.com nexusmods.com roblox.com",
        ),
        (
            "Video",
            "youtube.com youtu.be netflix.com vimeo.com twitch.tv disneyplus.com",
        ),
        (
            "Music",
            "spotify.com bandcamp.com soundcloud.com music.apple.com deezer.com",
        ),
        (
            "Reading",
            "wikipedia.org arxiv.org medium.com substack.com archive.org",
        ),
        (
            "Shopping",
            "amazon.com amazon.co.uk ebay.co.uk ebay.com etsy.com",
        ),
        (
            "Social",
            "reddit.com bsky.app x.com instagram.com facebook.com threads.net discord.com",
        ),
    ] {
        if sites
            .split_whitespace()
            .any(|d| h == d || h.strip_suffix(d).is_some_and(|x| x.ends_with('.')))
        {
            return Some(name);
        }
    }
    None
}
fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() < 79. && (a.y - b.y).abs() < 59.
}
fn clean(s: &str, len: usize) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(len)
        .collect::<String>()
        .trim()
        .to_string()
}
const MAX: usize = 1000;
impl Board {
    pub fn saved_icon(&self, site: &IconSite) -> Option<&str> {
        self.items
            .iter()
            .find(|card| !card.icon.is_empty() && site.contains(card))
            .map(|card| card.icon.as_str())
    }
    pub fn refresh_icon(&mut self, site: &IconSite, icon: &str) -> bool {
        let mut changed = false;
        if !icon.is_empty() {
            for card in &mut self.items {
                if site.contains(card) && card.icon != icon {
                    icon.clone_into(&mut card.icon);
                    changed = true;
                }
            }
        }
        changed
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let board: Self = serde_json::from_slice(bytes).map_err(|_| "Invalid Home file.")?;
        let mut urls = HashSet::new();
        let mut ids = HashSet::new();
        if board.items.len() > MAX
            || board.groups.len() > MAX / 2
            || !board.camera.centre.valid()
            || !(0.45..=2.).contains(&board.camera.zoom)
            || !board.groups.iter().all(|g| {
                ids.insert(g.id)
                    && !g.name.is_empty()
                    && clean(&g.name, 36) == g.name
                    && board.members(g.id).len() >= 2
            })
            || !board.items.iter().all(|t| {
                t.at.valid()
                    && t.group.is_none_or(|id| ids.contains(&id))
                    && urls.insert(&t.url)
                    && library_url(&t.url).is_ok_and(|u| u.as_str() == t.url)
                    && clean(&t.title, 256) == t.title
                    && (t.icon.is_empty()
                        || (t.icon.len() == 5464
                            && STANDARD.decode(&t.icon).is_ok_and(|d| d.len() == 4096)))
            })
        {
            return Err("Invalid Home layout.".into());
        }
        Ok(board)
    }
    pub fn open(profile: &Path) -> Result<Self, String> {
        use std::io::Read;
        match std::fs::File::open(profile.join("home.json")) {
            Ok(f) => {
                let mut data = Vec::new();
                if f.take(16 * 1024 * 1024 + 1).read_to_end(&mut data).is_err()
                    || data.len() > 16 * 1024 * 1024
                {
                    return Err("Cannot read Home.".into());
                }
                Self::decode(&data)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }
    pub fn persist(&self, profile: &Path) -> Result<(), String> {
        if !self.camera.centre.valid() || self.items.iter().any(|c| !c.at.valid()) {
            return Err("Move closer to the centre of Home.".into());
        }
        write_data(&profile.join("home.json"), self)
            .map_err(|e| format!("Home could not be saved. {e}"))
    }
    /// Fit the board without moving saved sites. Search stays fixed at (0,0).
    /// Try small shifts in both directions before sacrificing zoom.
    pub fn fit(&mut self, half: Point, search_half: f32) {
        let Some(first) = self.items.first() else {
            self.camera = Camera::default();
            return;
        };
        let (mut a, mut z) = (first.at, first.at);
        for t in &self.items {
            a.x = a.x.min(t.at.x);
            a.y = a.y.min(t.at.y);
            z.x = z.x.max(t.at.x);
            z.y = z.y.max(t.at.y);
        }
        let centre = (a + z) * 0.5;
        let mut zoom = ((2. * half.x - 40.) / (z.x - a.x + 80.))
            .min((2. * half.y - 84.) / (z.y - a.y + 60.))
            .clamp(0.45, 1.);
        let mut best = usize::MAX;
        loop {
            let max_offset = (half.y - 10. - ((z.y - a.y) * 0.5 + 21.) * zoom).max(0.);
            let step = (max_offset / 32.).max(6.);
            for i in 0..=32 {
                let shift = i as f32 * step;
                if shift > max_offset {
                    break;
                }
                for offset in [shift, -shift] {
                    let candidate = Camera {
                        centre: centre + Point::new(0., offset / zoom),
                        zoom,
                    };
                    if !candidate.centre.valid() {
                        continue;
                    }
                    let collisions = if search_half > 0. {
                        self.items
                            .iter()
                            .filter(|t| {
                                let p = candidate.screen(t.at);
                                p.x.abs() < search_half + 32. * zoom + 6.
                                    && p.y.abs() < 30. + 21. * zoom
                            })
                            .count()
                    } else {
                        0
                    };
                    if collisions < best {
                        self.camera = candidate;
                        best = collisions;
                        if best == 0 {
                            return;
                        }
                    }
                }
            }
            if zoom <= 0.45 {
                break;
            }
            zoom = (zoom - 0.05).max(0.45);
        }
    }
    pub fn members(&self, id: u32) -> Vec<usize> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(i, c)| (c.group == Some(id)).then_some(i))
            .collect()
    }
    pub fn visible(&self, i: usize) -> bool {
        self.items[i].group.is_none_or(|id| {
            !self.groups.iter().any(|g| g.id == id && g.closed)
                || !self.items[..i].iter().any(|c| c.group == Some(id))
        })
    }
    pub fn toggle(&mut self, id: u32) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            g.closed = !g.closed;
        }
    }
    pub fn rename(&mut self, id: u32, name: &str) -> Result<(), String> {
        let name = clean(name, 36);
        if name.is_empty() {
            return Err("Enter a group name.".into());
        }
        let g = self
            .groups
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or("Group no longer exists.")?;
        g.name = name;
        g.auto = false;
        Ok(())
    }
    fn prune(&mut self) {
        self.groups.retain(|g| {
            self.items
                .iter()
                .filter(|t| t.group == Some(g.id))
                .take(2)
                .count()
                == 2
        });
        for c in &mut self.items {
            if c.group
                .is_some_and(|id| !self.groups.iter().any(|g| g.id == id))
            {
                c.group = None;
            }
        }
    }
    pub fn remove(&mut self, ids: &[usize]) {
        let mut i = 0;
        self.items.retain(|_| {
            i += 1;
            !ids.contains(&(i - 1))
        });
        self.prune();
    }
    pub fn ungroup(&mut self, ids: &[usize]) {
        for &i in ids {
            self.items[i].group = None;
            self.items[i].manual = true
        }
        self.prune();
    }
    pub fn move_by(&mut self, ids: &[usize], delta: Point) {
        for &i in ids {
            let t = &mut self.items[i];
            t.at = t.at + delta;
            t.manual = true;
            if let Some(g) = self.groups.iter_mut().find(|g| Some(g.id) == t.group) {
                g.auto = false;
            }
        }
    }
    // Try the visible area first. The spiral expands only when it fills up.
    fn free(&self, anchor: Point, half: Point, skip: Option<usize>, cluster: bool) -> Point {
        let z = self.camera.zoom;
        let mut fallback = None;
        for n in 0..(self.items.len() * 12 + 150) {
            let a = (n + self.items.len()) as f32 * 2.3999631;
            let r = (n as f32 + 1.).sqrt();
            let delta = if cluster {
                Point::new(a.cos() * 88., a.sin() * 67.) * r
            } else {
                Point::new(a.cos() * 118., a.sin() * 78.) * r
            };
            let p = anchor + delta;
            let q = self.camera.screen(p);
            if (q.x.abs() < 245. + 34. * z && q.y.abs() < 33. + 24. * z)
                || self
                    .items
                    .iter()
                    .enumerate()
                    .any(|(i, c)| Some(i) != skip && near(p, c.at))
            {
                continue;
            }
            if q.x.abs() < half.x - 38. * z && q.y.abs() < half.y - 26. * z {
                return p;
            }
            if fallback.is_none() {
                fallback = Some(p);
            }
            if n > 80 && fallback.is_some() {
                break;
            }
        }
        fallback.unwrap_or(anchor + Point::new(0., 90.))
    }
    fn create_group(&mut self, at: usize, name: &str, auto: bool) -> u32 {
        let id = (1..)
            .find(|&n| !self.groups.iter().any(|g| g.id == n))
            .unwrap();
        self.groups.push(Group {
            id,
            name: name.into(),
            closed: false,
            auto,
        });
        self.items[at].group = Some(id);
        id
    }
    /// The target stays where it was. Only the dropped cards get new positions.
    pub fn join(&mut self, moving: &[usize], target: usize) -> Option<u32> {
        if moving.is_empty() || moving.contains(&target) {
            return None;
        }
        let id = self.items[target]
            .group
            .unwrap_or_else(|| self.create_group(target, "Group", false));
        self.items[target].manual = true;
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == id) {
            g.auto = false;
            g.closed = false;
        }
        for &i in moving {
            let p = self.free(self.items[target].at, Point::new(1e6, 1e6), Some(i), true);
            let t = &mut self.items[i];
            t.group = Some(id);
            t.at = p;
            t.manual = true;
        }
        self.prune();
        Some(id)
    }
    pub fn save(
        &mut self,
        url: &str,
        title: &str,
        icon: String,
        auto: bool,
        half: Point,
    ) -> Result<usize, String> {
        let url = library_url(url)?;
        let title = clean(title, 256);
        let existing = self.items.iter().position(|c| c.url == url.as_str());
        let icon = if icon.is_empty() && existing.is_none_or(|i| self.items[i].icon.is_empty()) {
            self.saved_icon(&IconSite::new(&url))
                .unwrap_or_default()
                .to_owned()
        } else {
            icon
        };
        if let Some(i) = existing {
            let card = &mut self.items[i];
            card.title = title;
            if !icon.is_empty() {
                card.icon = icon
            }
            return Ok(i);
        }
        if self.items.len() >= MAX {
            return Err("Home has 1,000 saved sites. Remove one to save another.".into());
        }
        let url = url.to_string();
        let mut group = None;
        let mut anchor = self.camera.centre;
        if auto && let Some(name) = category(&url) {
            group = self
                .groups
                .iter()
                .find(|g| g.auto && g.name == name)
                .map(|g| g.id);
            if group.is_none()
                && let Some(other) = self
                    .items
                    .iter()
                    .position(|t| !t.manual && t.group.is_none() && category(&t.url) == Some(name))
            {
                group = Some(self.create_group(other, name, true))
            }
            if group.is_some()
                && let Some(first) = self.items.iter().find(|c| c.group == group)
            {
                anchor = first.at;
            }
        }
        let at = self.free(anchor, half, None, group.is_some());
        self.items.push(Card {
            url,
            title,
            icon,
            at,
            pinned: false,
            group,
            manual: !auto,
        });
        Ok(self.items.len() - 1)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn put(b: &mut Board, url: &str, auto: bool) -> usize {
        b.save(url, "Test", String::new(), auto, Point::new(500., 320.))
            .unwrap()
    }
    #[test]
    fn saving_before_the_icon_arrives_reuses_only_the_same_origin() {
        let mut b = Board::default();
        let icon = STANDARD.encode([20, 30, 40, 255].repeat(1024));
        let original = put(&mut b, "https://example.org/", false);
        b.items[original].icon = icon.clone();
        let mut b = Board::decode(&serde_json::to_vec(&b).unwrap()).unwrap();
        let second = put(&mut b, "https://EXAMPLE.org:443/new?search=1", false);
        assert_eq!(b.items[second].icon, icon);
        for url in [
            "http://example.org/",
            "https://example.org:8443/",
            "https://example.org.other/",
            "https://www.example.org/",
        ] {
            let i = put(&mut b, url, false);
            assert!(b.items[i].icon.is_empty());
        }
    }
    #[test]
    fn a_refresh_changes_only_matching_icons_and_never_recreates_a_removed_card() {
        let mut b = Board::default();
        let first = put(&mut b, "https://example.org/notes", false);
        let second = put(&mut b, "https://example.org/other", false);
        let third = put(&mut b, "https://example.org:8080/", false);
        b.items[first].pinned = true;
        let at = b.items[first].at;
        let site = IconSite::new(&library_url("https://example.org/private?token=123").unwrap());
        let icon = STANDARD.encode([20, 30, 40, 255].repeat(1024));
        assert!(b.refresh_icon(&site, &icon));
        assert!(!b.refresh_icon(&site, &icon));
        assert!(!b.refresh_icon(&site, ""));
        assert_eq!(b.items[first].icon, icon);
        assert_eq!(b.items[second].icon, icon);
        assert!(b.items[third].icon.is_empty());
        assert_eq!(b.items[first].at, at);
        assert!(b.items[first].pinned);
        assert!(!serde_json::to_string(&b).unwrap().contains("private"));
        b.remove(&[first, second]);
        assert!(!b.refresh_icon(&site, &icon));
        assert_eq!(b.items.len(), 1);
    }
    #[test]
    fn saving_is_idempotent_and_respects_manual_layout() {
        let mut b = Board::default();
        let n = put(&mut b, "https://github.com/example", true);
        b.move_by(&[n], Point::new(240., 20.));
        let at = b.items[n].at;
        b.items[n].pinned = true;
        put(&mut b, "https://github.com/example", true);
        put(&mut b, "https://docs.rs/url", true);
        assert_eq!(b.items.len(), 2);
        assert!(b.items[n].pinned && b.items[n].group.is_none());
        assert_eq!(b.items[n].at, at);
        assert!(
            b.save("file:///private", "", "".into(), false, Point::default())
                .is_err()
        );
    }
    #[test]
    fn manual_groups_override_automatic_and_survive_restart() {
        let mut b = Board::default();
        put(&mut b, "https://github.com/", true);
        put(&mut b, "https://docs.rs/", true);
        let old = b.items[0].group.unwrap();
        assert_eq!(b.items[1].group, Some(old));
        put(&mut b, "https://music.example/", false);
        let g = b.join(&[0], 2).unwrap();
        assert!(b.items[1].group.is_none());
        b.rename(g, "  Later ").unwrap();
        b.toggle(g);
        assert_eq!(b.members(g), vec![0, 2]);
        assert!(b.visible(0) && !b.visible(2));
        let bytes = serde_json::to_vec(&b).unwrap();
        let mut b = Board::decode(&bytes).unwrap();
        assert_eq!(b.groups[0].name, "Later");
        b.remove(&[2]);
        assert!(b.groups.is_empty() && b.items[0].group.is_none());
    }
    #[test]
    fn sparse_placement_leaves_the_search_bar_free() {
        let mut b = Board::default();
        for i in 0..30 {
            let n = put(&mut b, &format!("https://example.org/{i}"), false);
            let p = b.items[n].at;
            assert!(p.x.abs() > 275. || p.y.abs() > 50.);
            assert!(b.items[..n].iter().all(|c| !near(c.at, p)));
        }
        assert!(Board::decode(b"{}").is_err());
        b.items[0].url = "https://a:b@example.org/".into();
        assert!(Board::decode(&serde_json::to_vec(&b).unwrap()).is_err());
    }
    #[test]
    fn camera_zooms_around_pointer() {
        let mut v = Camera::default();
        let anchor = Point::new(-92., 71.);
        let original = v.world(anchor);
        v.zoom_at(anchor, 1.7);
        assert!((v.screen(original).x - anchor.x).abs() < 0.001);
        v.zoom_at(anchor, 100.);
        assert_eq!(v.zoom, 2.);
        assert!(v.world(anchor).y.is_finite());
    }
}

#[test]
fn failed_commit_leaves_old_file_intact() {
    let path = std::env::temp_dir().join(format!("glass06-board-{}", std::process::id()));
    let mut b = Board::default();
    b.save(
        "https://example.org/",
        "Test",
        String::new(),
        false,
        Point::new(400., 300.),
    )
    .unwrap();
    b.persist(&path).unwrap();
    b.items[0].at.x = f32::INFINITY;
    assert!(b.persist(&path).is_err());
    let mut saved = Board::open(&path).unwrap();
    assert_eq!(saved.items[0].url, "https://example.org/");
    saved.ungroup(&[0]);
    std::fs::remove_file(path.join("home.json")).unwrap();
    std::fs::remove_dir(path).unwrap();
}
#[test]
fn fit_preserves_layout_and_leaves_search_clear() {
    let mut b = Board::default();
    for (n, y) in [-200., 70., 340.].into_iter().enumerate() {
        b.save(
            &format!("https://example.com/{n}"),
            &format!("{} x", "a".repeat(255)),
            String::new(),
            false,
            Point::new(600., 450.),
        )
        .unwrap();
        b.items[n].at = Point::new(0., y);
    }
    b.fit(Point::new(600., 450.), 235.);
    assert_eq!(b.items[1].at.y, 70.);
    for t in &b.items {
        let p = b.camera.screen(t.at);
        assert!(p.y.abs() > 24. + 21. * b.camera.zoom && p.y.abs() < 429.);
    }
    assert!(Board::decode(&serde_json::to_vec(&b).unwrap()).is_ok());
}
