if [ -n "${BASH_ENV-}" ]; then
  eval "_meh_theirs=\"$BASH_ENV\""
  if [ -r "$_meh_theirs" ]; then . "$_meh_theirs"; fi
fi
export PATH="$_meh_first${PATH:+:$PATH}"
unset _meh_first _meh_bash _meh_zsh _meh_theirs
