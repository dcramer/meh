if [ "${BASH_ENV-}" = "$_meh_bash" ]; then
  if [ -n "${MEH_BASH_ENV+x}" ]; then export BASH_ENV="$MEH_BASH_ENV"; else unset BASH_ENV; fi
fi
if [ "${ZDOTDIR-}" = "$_meh_zsh" ]; then
  if [ -n "${MEH_ZDOTDIR+x}" ]; then export ZDOTDIR="$MEH_ZDOTDIR"; else unset ZDOTDIR; fi
fi
unset MEH_BASH_ENV MEH_ZDOTDIR
