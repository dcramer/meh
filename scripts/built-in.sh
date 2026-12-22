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
MEH_RELEASE_KEYS=${MEH_RELEASE_KEYS:-$(tr '\n' ' ' < scripts/release-keys.txt)}
MEH_NIGHTLY_KEYS=${MEH_NIGHTLY_KEYS-$(tr '\n' ' ' < scripts/nightly-keys.txt)}
MEH_BUILT_FOR=${MEH_BUILT_FOR:-dev}
export MEH_RELEASE_KEYS MEH_NIGHTLY_KEYS MEH_BUILT_FOR
[ -z "$not_built_in" ] || echo "building without$not_built_in, which gh couldn't read from GitHub. Is it signed in? gh auth status says" >&2
