#!/bin/sh

set -eu

fail() { echo "$*" >&2; exit 1; }

command=${1:-}
[ -n "$command" ] || fail 'use: scripts/ios-cache.sh shared|prune|replace|stamp ...'
shift

case "$command" in
  stamp)
    stamp_file=$1
    cat "$stamp_file" 2> /dev/null || echo none
    ;;
  shared)
    lock=$1
    shift
    stamp_file=''
    seen_out=''
    if [ "${1:-}" = --record ]; then
      stamp_file=$2
      seen_out=$3
      shift 3
    fi
    [ "${1:-}" = -- ] && shift
    [ $# -gt 0 ] || fail 'give a command to run'
    mkdir -p "$(dirname "$lock")"
    exec perl -MFcntl=:flock -e '
      my ($lock, $stamp_file, $seen_out) = splice(@ARGV, 0, 3);
      open my $fh, "+>>", $lock or die "cannot open $lock: $!\n";
      flock $fh, LOCK_SH or die "cannot lock $lock: $!\n";
      if ($seen_out ne "") {
        my $current = "none";
        if ($stamp_file ne "" && open my $in, "<", $stamp_file) {
          $current = <$in> // "none";
          chomp $current;
          close $in;
        }
        open my $out, ">", $seen_out or die "cannot write $seen_out: $!\n";
        print $out "$current\n";
        close $out;
      }
      my $pid = fork();
      die "cannot fork: $!\n" unless defined $pid;
      if ($pid == 0) {
        exec @ARGV or die "cannot exec $ARGV[0]: $!\n";
      }
      for my $sig (qw(INT TERM HUP)) {
        $SIG{$sig} = sub { kill $sig, $pid };
      }
      waitpid $pid, 0;
      exit(($? & 127) ? 128 + ($? & 127) : ($? >> 8));
    ' "$lock" "$stamp_file" "$seen_out" "$@"
    ;;
  prune)
    lock=$1
    stamp_file=$2
    cache=$3
    mkdir -p "$(dirname "$lock")" "$(dirname "$stamp_file")"
    exec perl -MFcntl=:flock -MTime::HiRes=time -e '
      my ($lock, $stamp_file, $cache) = @ARGV;
      open my $fh, "+>>", $lock or die "cannot open $lock: $!\n";
      exit 0 unless flock $fh, LOCK_EX | LOCK_NB;
      exit 0 unless -e $cache;
      system("rm", "-rf", $cache) == 0 or die "cannot remove $cache\n";
      open my $sf, ">", $stamp_file or die "cannot write $stamp_file: $!\n";
      printf $sf "%d-%.6f\n", $$, time();
      close $sf;
      print "deleted the shared compilation cache, since space is short\n";
    ' "$lock" "$stamp_file" "$cache"
    ;;
  replace)
    lock=$1
    stamp_file=$2
    cache=$3
    seen=$4
    mkdir -p "$(dirname "$lock")" "$(dirname "$stamp_file")"
    exec perl -MFcntl=:flock -MTime::HiRes=time -e '
      $| = 1;
      my ($lock, $stamp_file, $cache, $seen) = @ARGV;
      open my $fh, "+>>", $lock or die "cannot open $lock: $!\n";
      unless (flock $fh, LOCK_EX | LOCK_NB) {
        print "waiting for active builds before replacing the compilation cache\n";
        flock $fh, LOCK_EX or die "cannot lock $lock: $!\n";
      }
      my $current = "none";
      if (open my $in, "<", $stamp_file) {
        $current = <$in> // "none";
        chomp $current;
        close $in;
      }
      if ($current eq $seen) {
        print "the compilation cache looks broken, so this deletes it and builds again\n";
        system("rm", "-rf", $cache) == 0 or die "cannot remove $cache\n";
        open my $sf, ">", $stamp_file or die "cannot write $stamp_file: $!\n";
        printf $sf "%d-%.6f\n", $$, time();
        close $sf;
      } else {
        print "the compilation cache was replaced by another build, so this builds again\n";
      }
    ' "$lock" "$stamp_file" "$cache" "$seen"
    ;;
  *)
    fail "don't know $command"
    ;;
esac
