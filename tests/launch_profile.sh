#!/usr/bin/env bash
# Use only an isolated test Wine prefix. A new profile has fictional data.
set -euo pipefail
: "${SUB_SEARCH_TEST_PREFIX:?Set SUB_SEARCH_TEST_PREFIX to an isolated test prefix}"
export WINEPREFIX="$SUB_SEARCH_TEST_PREFIX" WINELOADER="${WINELOADER:-wine}" WINEDEBUG=-all
old=$(realpath "${1:?Pass the extracted 0.8 application folder}")
new=$(realpath "${2:?Pass the extracted 0.9 application folder}")
testdir=$(mktemp -d /tmp/subsearch-test.XXXXXXXX)
echo "Synthetic profile test in $testdir"
for name in old new; do
    mkdir "$testdir/$name"
    cp "${!name}/Sub Search.exe" "${!name}/WebView2Loader.dll" "$testdir/$name/"
done
cd "$testdir"
folder=data/SubSearchPreview08
mkdir -p "$folder/WebView2"
printf skipped > "$folder/password-setup"
printf synthetic > "$folder/WebView2/test-marker"
touch "$folder/search-pair-chosen"
cat > "$folder/glass.json" <<'JSON'
{"settings":{"mode":"solid","search":"bing","home_search":"google","toolbar_opacity":82},"bookmarks":[{"title":"Test bookmark","url":"https://test.invalid/","time":123}],"history":[{"title":"Demo","url":"https://example.invalid/","time":456}]}
JSON
cat > "$folder/home.json" <<'JSON'
{"items":[{"url":"https://test.invalid/","title":"Home survived","icon":"","at":{"x":195,"y":-142},"pinned":true,"group":null,"manual":true}],"groups":[],"camera":{"centre":{"x":0,"y":0},"zoom":1.0}}
JSON
sha256sum "$folder"/{password-setup,glass.json,home.json,search-pair-chosen,WebView2/test-marker} > before.txt
cat >run.cmd <<CMD
@echo off
set "LOCALAPPDATA=Z:${testdir//\//\\}\data"
"%1\Sub Search.exe"
CMD
xvfb-run -a -s '-screen 0 1440x900x24 -nolisten tcp' bash -eu <<'DESKTOP'
dbus-run-session -- xfwm4 --compositor=off >window-manager.log 2>&1 &
sleep .7
timeout 55 "$WINELOADER" cmd /c echo ready >warm.log 2>&1
run_one(){
  timeout 50 "$WINELOADER" cmd /c run.cmd "$1" >"$2.log" 2>&1 &
  app=$!
  win=$(timeout 35 xdotool search --sync --onlyvisible --name '^Sub Search$'|head -1)
  test -n "$win"
  xdotool windowactivate --sync "$win"
  sleep 1.6
  import -window "$win" "$2.png"
  test "$(xdotool getactivewindow)" = "$win"
  xdotool key alt+F4
  wait "$app"
  sha256sum --check before.txt
  test "$(find data -mindepth 1 -maxdepth 1 -type d | wc -l)" -eq 1
  echo "PASS $2"
  sleep .6
}
run_one old previous
run_one new upgrade
run_one new relaunch
DESKTOP
