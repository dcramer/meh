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

