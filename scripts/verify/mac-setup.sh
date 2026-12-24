#!/bin/bash

set -euo pipefail
export PATH=/usr/bin:/bin:/usr/sbin:/sbin
where=$1
is_vm() { [ "$where" = vm ]; }
is_vm || { [ "${GITHUB_ACTIONS:-}" = true ] && [ "${RUNNER_ENVIRONMENT:-}" = github-hosted ]; } || { echo "this changes the whole Mac, so it's only for a VM, or for one of GitHub's that's thrown away afterwards" >&2; exit 1; }

is_vm || sudo mdutil -a -i off > /dev/null
swiftc -o ~/screen ~/screen.swift
if is_vm; then
  arch -x86_64 /usr/bin/true
  sudo mkdir -p /opt/node
  sudo tar -xzf ~/sent/node.tar.gz -C /opt/node --strip-components 1
  rm -rf ~/sent
fi
/opt/node/bin/node --version
for what in ComputerName HostName LocalHostName; do sudo scutil --set "$what" desk; done
echo '127.0.0.1 meh.tools' | sudo tee -a /etc/hosts > /dev/null

if is_vm; then
  agent=$(realpath /opt/homebrew/bin/tart-guest-agent)
  for its in '/Library' "$HOME/Library"; do
    for app in com.apple.finder com.apple.systemevents; do
      sudo sqlite3 "$its/Application Support/com.apple.TCC/TCC.db" "insert or replace into access
        (service, client_type, client, auth_value, auth_reason, auth_version, indirect_object_identifier_type, indirect_object_identifier)
        values ('kTCCServiceAppleEvents', 1, '$agent', 2, 0, 1, 0, '$app')"
    done
  done
fi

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
if is_vm; then
  sudo rm -f /Library/Preferences/com.apple.windowserver.displays.plist
  sync
else
  launchctl bootout "gui/$(id -u)/com.apple.notificationcenterui.agent" || true
  defaults write com.apple.dock autohide -bool true
  killall Dock
  for _ in {1..60}; do
    [ "$(sysctl -n vm.loadavg | awk '{ print int($2) }')" -ge "$(sysctl -n hw.ncpu)" ] || break
    sleep 5
  done
  uptime
fi
