BEGIN { alarm 2 } use IO::Socket::UNIX;
$SIG{ALRM} = sub { die qq[late\n] };
$SIG{PIPE} = q[IGNORE];
exit 0 unless @ARGV == 4;
my ($p, $m, $e, $n) = @ARGV;
exit 0 unless length $p and $m =~ /\A[0-9a-f]{32}\z/ and $e =~ /\A[A-Za-z]{1,32}\z/ and $n =~ /\A[a-z_]{0,32}\z/;
my $x = q[];
eval { eval {
    alarm 1;
    binmode STDIN;
    my $in = q[];
    while (length($in) <= 1048576) { my $got = read(STDIN, $in, 65536, length $in); last unless $got; }
    if (length($in) <= 1048576) {
        require JSON::PP;
        my $j = JSON::PP->new->utf8->decode($in);
        if (ref($j) eq q[HASH]) {
            my $y = q[];
            for my $f ([q[tool_use_id], qr/\A[A-Za-z0-9_-]{1,64}\z/], [q[agent_id], qr/\A[A-Za-z0-9_-]{1,64}\z/], [q[session_id], qr/\A[A-Za-z0-9-]{1,64}\z/], [q[source], qr/\A[a-z_]{1,32}\z/]) {
                next if $f->[0] eq q[source] and $e ne q[SessionStart];
                my $v = $j->{$f->[0]};
                $y .= q[,"] . $f->[0] . q[":"] . $v . q["] if defined $v and not ref $v and $v =~ $f->[1] and not length($v & q[]);
            }
            $x = $y;
        }
    }
    1;
}; alarm 0; 1; };
eval {
    alarm 1;
    my $l = q[{"v":1,"mark":"] . $m . q[","event":{"hook_event_name":"] . $e . q["] . (length $n ? q[,"notification_type":"] . $n . q["] : q[]) . $x . qq[}}\n];
    my $s = IO::Socket::UNIX->new(Peer => $p) or die qq[closed\n];
    print {$s} $l;
    shutdown($s, 1);
    my $b;
    sysread($s, $b, 1);
    1 while read(STDIN, $b, 65536);
    1;
};
exit 0;
