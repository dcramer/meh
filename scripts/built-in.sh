from_this_clone() {
  eval "[ -z \"\${$1+set}\" ]" || return 0
  value=$(git config "$2") || return 0
  export "$1=$value"
}
from_this_clone MEH_SENTRY_DSN meh.sentryDsn
from_this_clone MEH_GITHUB_APP meh.githubApp
from_this_clone MEH_SENTRY_APP meh.sentryApp
