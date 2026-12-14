# Measuring search speed in Sub Search

## Measuring your Windows installation

Close Sub Search. Open PowerShell in the extracted folder and run the following command.

```powershell
& ".\Sub Search.exe" --time-search
```

Try a harmless query in the centre Google box. Keep the results tab selected. For a repeat, click the house button on that same tab and search again. Use Ctrl+T to start a fresh tab. Close Sub Search and launch normally to turn timing off.

The optional timer appends a row to `%LOCALAPPDATA%\SubSearchPreview08\search-timings.csv` for each matching observation. The file has three columns and no header.

| Column | Meaning |
| --- | --- |
| 1 | `fresh` when Sub Search needs to attach a controller, including a prepared one, or `repeat` when it can reuse the attached controller |
| 2 | Milliseconds from submission to the call that starts navigation |
| 3 | Milliseconds from submission to the first successful visibility check |

The second number includes any remaining engine startup and setup. The third includes those delays plus network and page work. The difference helps isolate the wait after navigation starts. A row contains no query, URL, page text or timestamp. The diagnostic stays local. Normal history, the WebView2 profile and the selected search provider still handle the search as usual.

The diagnostic checks for a visible linked result heading on a new `https://www.google.com/search` document about every 40 ms. It approximates visibility. It can miss results for a different layout or domain, consent prompts, challenges, a reused document or a load over 15 seconds. Switching tabs or minimising can cancel a sample. Missing samples do not count as zero. The visibility check passed against a local fixture. The full diagnostic still needs a live Windows WebView2 run.

## Historical measurements from Glass 0.6.2

Both boxes default to Google. The WebView2 startup, navigation queue and search submission code are unchanged from 0.6.1. The provider upgrade runs when reading the profile. No extra page or provider request is needed to submit a search.

A Windows release test under Wine compared the archived and new Rust URL builders, including queuing the target for a prepared controller. It used `youtube` as input and alternated the two implementations over 30 measured batches of 20,000 submissions after four warm-up batches. Home medians were 1.106 µs and 1.102 µs per submission. Address bar medians were 1.007 µs for DuckDuckGo and 1.069 µs for Google. These figures cover local URL preparation and queuing only. The network, page rendering and engine startup are excluded.

## Offline comparison in standalone Chromium

This test isolates the extra navigation in the 0.6 fresh-tab path. It models both sequences in Playwright. It excludes the Windows editor, WebView2 startup, controller creation and desktop composition. The offline figures include Playwright routing and local page rendering. They cannot predict a speedup on Google.

From the source directory, use Node.js with Playwright installed. Set `CHROMIUM` to an executable path if needed. The default is `/usr/bin/chromium` when present or Playwright's Chromium otherwise.

```sh
node tests/search.cjs
```

The default run serves the bundled Home page and a fixed result locally, blocking other page requests. It alternates the order of the two paths over ten pairs in one running browser. Each path starts in its own new context. The first 0.6 submission waits for Home to load before requesting results. The first 0.6.1 submission goes straight to results. For the repeat control, both return to Home before timing a second direct submission in the same tab.

Timing starts at the trusted Enter keydown in a test input. It ends one animation frame after a nonempty linked result heading passes the visibility check and the centre of that heading passes a viewport hit test. This estimates when a result is visible. It can miss a different results layout.

## Offline sample from the 0.6.1 release

Linux, Chromium 156.0.8078.79, Playwright 1.62.1. Medians in milliseconds, ten observations per cell.

| Modelled sequence | Fresh tab | Repeat |
| --- | ---: | ---: |
| 0.6 | 201.2 | 125.1 |
| 0.6.1 | 83.9 | 126.4 |

The table shows the 0.6.1 release run with compilation finished. See [verification](verification.md) for the latest offline rerun. An earlier comparison measured 182.6 and 87.0 ms for fresh tabs, and 116.9 and 112.8 ms for repeats. A run during compilation took longer across all four cells. The repeat paths are identical. Variation there illustrates run-to-run noise. The command prints individual observations alongside the medians. The offline suite also checks that the Windows visibility probe accepts a visible heading and ignores a hidden one.

## Optional live trial

`node tests/search.cjs --google` sends one fresh-tab direct search for `rust programming language` to Google in an empty temporary context. It does not retry or interact with consent or challenge pages. The first Linux trial stopped at `net::ERR_CERT_AUTHORITY_INVALID`. A second run timed out without detecting a visible result in 15 seconds. Certificate verification stayed enabled. No live result timing was obtained.
