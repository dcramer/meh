settings() { cat "${MEH_HOME:-$HOME/.meh}/meh.json" 2> /dev/null; }

own_role() { settings | sed -n 's/.*"role": *"\([a-z]*\)".*/\1/p' | head -n 1; }

own_device() { settings | sed -n 's/^  "device": *"\([^"]*\)".*/\1/p'; }

own_gateway() { settings | sed -n 's/.*"gateway": *"\([^"]*\)".*/\1/p' | head -n 1; }

own_path() {
  folder=$(mktemp -d) || return 0
  MEH_SAYS=$folder/path "$1" -lic 'printf "%s\n" "$PATH" > "$MEH_SAYS"' < /dev/null > /dev/null 2>&1 &
  asking=$!
  tries=0
  while [ ! -s "$folder/path" ] && kill -0 "$asking" 2> /dev/null && [ "$tries" -lt 100 ]; do
    sleep 0.1
    tries=$((tries + 1))
  done
  found=$(cat "$folder/path" 2> /dev/null)
  kill "$asking" 2> /dev/null
  rm -rf "$folder"
  [ -z "$found" ] || PATH=$found
}

