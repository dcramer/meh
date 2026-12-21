not_built_in=''
from_this_clone_or_github() {
  eval "[ -z \"\${$1+set}\" ]" || return 0
  if ! value=$(git config "$2"); then
    value=$(GH_PROMPT_DISABLED=1 gh variable get "$1" < /dev/null 2> /dev/null) || value=''
    if [ -n "$value" ]; then
      git config "$2" "$value" 2> /dev/null || :
    else
      not_built_in="$not_built_in $1"
    fi
  fi
  export "$1=$value"
}
from_this_clone_or_github MEH_SENTRY_DSN meh.sentryDsn
from_this_clone_or_github MEH_GITHUB_APP meh.githubApp
from_this_clone_or_github MEH_SENTRY_APP meh.sentryApp
if [ -z "${MEH_RELEASE_KEYS:-}" ]; then
  if MEH_RELEASE_KEYS=$(GH_PROMPT_DISABLED=1 gh variable get MEH_RELEASE_KEYS < /dev/null 2> /dev/null) && [ -n "$MEH_RELEASE_KEYS" ]; then
    git config meh.releaseKeys "$MEH_RELEASE_KEYS" 2> /dev/null || :
  else
    MEH_RELEASE_KEYS=$(git config meh.releaseKeys) || MEH_RELEASE_KEYS=''
  fi
  MEH_DEV_BUILD=yes
  export MEH_DEV_BUILD
  if [ -n "$MEH_RELEASE_KEYS" ]; then
    export MEH_RELEASE_KEYS
  else
    unset MEH_RELEASE_KEYS
    not_built_in="$not_built_in MEH_RELEASE_KEYS"
  fi
fi
[ -z "$not_built_in" ] || echo "building without$not_built_in, which gh couldn't read from GitHub. Is it signed in? gh auth status says" >&2
