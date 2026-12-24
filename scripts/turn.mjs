import { spawn } from 'node:child_process';
import { mkdirSync } from 'node:fs';
import { dirname } from 'node:path';

const HOLDS = `
use Fcntl ':flock';
use IO::Handle;
STDOUT->autoflush(1);
my ($file, $who) = @ARGV;
open my $turn, '+>>', $file or die "cannot open $file: $!\\n";
unless (flock $turn, LOCK_EX | LOCK_NB) {
  seek $turn, 0, 0;
  my $before = <$turn> // '';
  chomp $before;
  print "after $before\\n";
  flock $turn, LOCK_EX or die "cannot lock $file: $!\\n";
}
truncate $turn, 0;
print $turn "$who\\n";
$turn->flush;
print "now\\n";
my %runs;
while (<STDIN>) {
  $runs{$1} = 1 if /^began (\\d+)$/;
  delete $runs{$1} if /^ended (\\d+)$/;
}
my $ends = time + 15;
kill 'TERM', map { -$_ } keys %runs;
while (my @left = grep { kill 0, -$_ } keys %runs) {
  kill 'KILL', map { -$_ } @left if time > $ends;
  select undef, undef, undef, 0.05;
}
`;

export function takeTurn(file, who, waitsFor) {
  mkdirSync(dirname(file), { recursive: true });
  const holder = spawn('perl', ['-e', HOLDS, file, who], { detached: true, stdio: ['pipe', 'pipe', 'inherit'] });
  holder.stdin.on('error', () => {});
  let said = '';
  const comes = new Promise((done, failed) => {
    holder.stdout.setEncoding('utf8').on('data', (data) => {
      said += data;
      const lines = said.split('\n');
      said = lines.pop();
      for (const line of lines) {
        if (line === 'now') done();
        else waitsFor(line.slice('after '.length));
      }
    });
    holder.on('error', failed);
    holder.on('close', () => failed(new Error('its turn ended before it came')));
  });
  const tell = (what) => (group) => holder.stdin.write(`${what} ${group}\n`);
  return { holder, comes, began: tell('began'), ended: tell('ended'), over: () => holder.stdin.end() };
}
