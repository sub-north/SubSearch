//! Pending requests are independent of the active tab. An asynchronous
//! controller can fulfil any pending request, including a newer replacement.
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
pub struct Request {
    pub id: usize,
    pub url: String,
    pub downloads: bool,
}
#[derive(Debug, PartialEq)]
pub enum Work {
    Wait,
    Environment,
    Controller,
    Go(Request),
}

#[derive(Default)]
pub struct Launch {
    busy: bool,
    warm: bool,
    pending: VecDeque<Request>,
}
impl Launch {
    pub fn preheat(&mut self) {
        self.warm = true;
    }
    pub fn enqueue(&mut self, id: usize, url: &str, downloads: bool) {
        self.cancel(id);
        self.pending.push_back(Request {
            id,
            url: url.to_owned(),
            downloads,
        });
    }
    pub fn contains(&self, id: usize) -> bool {
        self.pending.iter().any(|r| r.id == id)
    }
    pub fn cancel(&mut self, id: usize) {
        self.pending.retain(|r| r.id != id);
    }
    pub fn complete(&mut self) {
        self.busy = false;
    }
    pub fn fail(&mut self) -> Vec<usize> {
        self.busy = false;
        self.warm = false;
        self.pending.drain(..).map(|r| r.id).collect()
    }
    pub fn work(&mut self, env: bool, ready: bool) -> Work {
        if self.busy || (!self.warm && self.pending.is_empty()) {
            return Work::Wait;
        }
        if ready {
            self.warm = false;
            return self.pending.pop_front().map_or(Work::Wait, Work::Go);
        }
        self.busy = true;
        if env {
            Work::Controller
        } else {
            Work::Environment
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::navigation::{HOME, destination_for};
    #[test]
    fn first_search_and_repeat_request_the_destination_directly() {
        let mut q = Launch::default();
        q.preheat();
        assert_eq!(q.work(false, false), Work::Environment);
        assert_eq!(q.work(false, false), Work::Wait);
        for i in 1..=2 {
            let target = destination_for(&format!("rust test {i}"), "google").unwrap();
            q.enqueue(1, target.as_str(), false);
            q.complete();
            assert_eq!(q.work(true, false), Work::Controller);
            q.complete();
            let Work::Go(r) = q.work(true, true) else {
                panic!()
            };
            assert_ne!(r.url, HOME);
            assert_eq!(
                r.url,
                format!("https://www.google.com/search?q=rust+test+{i}")
            );
            assert_eq!(q.work(true, false), Work::Wait);
        }
    }
    #[test]
    fn focus_is_speculative_and_does_not_create_a_request() {
        let mut q = Launch::default();
        q.preheat();
        q.preheat();
        assert_eq!(q.work(true, false), Work::Controller);
        assert_eq!(q.work(true, false), Work::Wait);
        q.complete();
        assert_eq!(q.work(true, true), Work::Wait);
        assert_eq!(q.work(true, false), Work::Wait);
        assert!(q.fail().is_empty());
    }
    #[test]
    fn only_latest_target_can_claim_the_controller() {
        let mut q = Launch::default();
        q.enqueue(1, "https://example.org/", false);
        assert_eq!(q.work(true, false), Work::Controller);
        q.enqueue(2, HOME, true);
        q.enqueue(1, "https://example.com/", false);
        q.cancel(2);
        q.complete();
        let Work::Go(r) = q.work(true, true) else {
            panic!()
        };
        assert_eq!(r.id, 1);
        assert_eq!(r.url, "https://example.com/");
        assert!(!r.downloads);
        assert_eq!(q.work(true, false), Work::Wait);
    }
    #[test]
    fn failure_resets_startup_and_can_retry() {
        let mut q = Launch::default();
        q.enqueue(7, HOME, true);
        assert_eq!(q.work(false, false), Work::Environment);
        assert_eq!(q.fail(), [7]);
        q.enqueue(8, HOME, true);
        assert_eq!(q.work(false, false), Work::Environment);
        q.complete();
        assert!(q.contains(8));
        q.cancel(8);
        assert_eq!(q.work(true, false), Work::Wait);
    }
}
