#!/bin/bash

set -euo pipefail
export PATH=/usr/bin:/bin:/usr/sbin:/sbin

arch -x86_64 /usr/bin/true
swiftc -o ~/screen ~/screen.swift
sudo mkdir -p /opt/node
sudo tar -xzf ~/sent/node.tar.gz -C /opt/node --strip-components 1
rm -rf ~/sent
/opt/node/bin/node --version
for what in ComputerName HostName LocalHostName; do sudo scutil --set "$what" desk; done
echo '127.0.0.1 meh.tools' | sudo tee -a /etc/hosts > /dev/null

agent=$(realpath /opt/homebrew/bin/tart-guest-agent)
for its in '/Library' "$HOME/Library"; do
  for app in com.apple.finder com.apple.systemevents; do
    sudo sqlite3 "$its/Application Support/com.apple.TCC/TCC.db" "insert or replace into access
      (service, client_type, client, auth_value, auth_reason, auth_version, indirect_object_identifier_type, indirect_object_identifier)
      values ('kTCCServiceAppleEvents', 1, '$agent', 2, 0, 1, 0, '$app')"
  done
done

sudo spctl --global-enable
sudo sqlite3 /var/db/SystemPolicyConfiguration/SystemPolicy \
  "update authority set disabled = 0 where label like '%Developer ID' or label = 'Testflight'"
sudo killall syspolicyd
sleep 1
spctl --status --verbose | grep -qx 'developer id enabled'

launchctl disable "gui/$(id -u)/com.apple.notificationcenterui.agent"
defaults write com.apple.loginwindow TALLogoutSavesState -bool false
defaults write com.apple.loginwindow LoginwindowLaunchesRelaunchApps -bool false
pkill -x Terminal || [ $? = 1 ]
rm -rf ~/Library/Saved\ Application\ State/*
asks() { ~/screen 'in:Setup Assistant' see; }
if pgrep -x 'Setup Assistant' > /dev/null; then ~/screen 'in:Setup Assistant' within:20 'click:Only Download Automatically'; fi
for _ in {1..20}; do
  still=$(asks)
  [ -n "$still" ] || break
  sleep 0.5
done
[ -z "$still" ] || { echo "the setup assistant stays open: $still" >&2; exit 1; }

defaults write com.apple.dock tilesize -int 32
~/screen "wallpaper:$HOME/wallpaper.png"
sudo rm -f /Library/Preferences/com.apple.windowserver.displays.plist
sync
