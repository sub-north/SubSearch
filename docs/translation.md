# Translate a page to English

On a supported HTTPS page, choose **Translate to English** from the browser menu. If WebView2 offers a language model, select **Download and translate** to install it. Language detection and translation can require separate downloads. Use the menu command again to cancel translation or restore unchanged text.

For automatic translation on future page loads, enable **Settings → General → Translate to English**. Automatic mode uses ready models and skips unavailable languages without showing a prompt. It never requests a model download.

Support depends on the WebView2 Runtime, site permissions, device and language pair. If translation is unavailable, check for WebView2 updates, try the site's English version or use an offline translation app. Updating WebView2 does not guarantee model support.

## What changes

Sub Search uses the browser's Translator API. When a language tag is missing, Sub Search can use the browser's LanguageDetector API on a short sample of eligible text. Sub Search has no online translation service. Translation runs inside the page, where the site's scripts can still observe text changes and control their own network activity.

Translation covers a single pass over ordinary text in the main document. It skips forms and editable controls, hidden content, code, frames and text marked to stay untranslated. It leaves links, markup and field values intact. Late updates, very long pages, images and text inside widgets can remain untranslated. Sentences split across formatting elements can lose context. Reloading clears the in-page undo history.

## Check support

Run `node tests/translate.cjs` with Node.js and Playwright. The test uses local fixtures and simulated browser APIs. It does not download models or establish WebView2 support. To check an installed Windows runtime, use a non-sensitive HTTPS document marked with a supported language such as Spanish. Try the menu command, check restoration, then enable automatic translation and reload the page.
