#!/bin/sh
# Install a login agent so the server keeps running after this terminal closes.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
label=com.trentdoesstuff.trmnl-server
plist="$HOME/Library/LaunchAgents/$label.plist"
domain="gui/$(id -u)"
# Login agents cannot read Documents, Desktop, or Downloads. Keep the
# program and the database beside each other, outside those folders.
app="$HOME/Library/Application Support/trmnl-server"
# launchd does not inherit your shell env, so bake the handle into the plist.
: "${X_USERNAME:?set X_USERNAME (X handle, no @) before running this script}"

cargo build --release --manifest-path "$root/Cargo.toml"
mkdir -p "$HOME/Library/LaunchAgents" "$app"
if [ -d "$root/data" ] && [ ! -L "$root/data" ]; then
  if [ -e "$app/data" ]; then
    echo "Both $root/data and $app/data exist; move one aside first." >&2
    exit 1
  fi
  mv "$root/data" "$app/data"
fi
mkdir -p "$app/data"
if [ ! -e "$root/data" ]; then
  ln -s "$app/data" "$root/data"
fi
cp "$root/target/release/trmnl-server" "$app/trmnl-server"
cat > "$plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$label</string>
  <key>ProgramArguments</key>
  <array>
    <string>$app/trmnl-server</string>
  </array>
  <key>WorkingDirectory</key>
  <string>$app</string>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <dict>
    <key>SuccessfulExit</key>
    <false/>
  </dict>
  <key>ThrottleInterval</key>
  <integer>10</integer>
  <key>StandardOutPath</key>
  <string>$app/data/launchd.log</string>
  <key>StandardErrorPath</key>
  <string>$app/data/launchd.log</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>$HOME</string>
    <key>X_USERNAME</key>
    <string>$X_USERNAME</string>
  </dict>
</dict>
</plist>
EOF

launchctl bootout "$domain/$label" 2>/dev/null || true
launchctl bootstrap "$domain" "$plist"
launchctl enable "$domain/$label"
launchctl kickstart -k "$domain/$label"
echo "Installed $plist"
