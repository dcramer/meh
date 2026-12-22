_meh_goes_on() {
  emulate -L zsh
  if [[ -o login && ! -o interactive && -o rcs ]]; then
    typeset -g _meh_kind=${(t)ZDOTDIR-} _meh_theirs=${ZDOTDIR-}
    typeset -g +r ZDOTDIR
    unset ZDOTDIR
    typeset -g +x ZDOTDIR=$_meh_zsh
  else
    _meh_ends
  fi
}
_meh_gives_back() {
  emulate -L zsh
  unset ZDOTDIR
  local flags=g
  if [[ $_meh_kind == *export* ]]; then flags+=x; fi
  if [[ $_meh_kind == *readonly* ]]; then flags+=r; fi
  if [[ -n $_meh_kind ]]; then typeset -$flags ZDOTDIR=$_meh_theirs; fi
}
_meh_ends() {
  emulate -L zsh
  export PATH=$_meh_first${PATH:+:$PATH}
  unset _meh_first _meh_bash _meh_zsh _meh_kind _meh_theirs
  unfunction _meh_goes_on _meh_gives_back _meh_ends
}
