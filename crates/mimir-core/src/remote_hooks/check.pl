BEGIN { alarm 3 } use Errno qw(ENOENT ECONNREFUSED); use IO::Socket::UNIX; use JSON::PP;
$SIG{PIPE} = q{IGNORE};
my %R = (deny => q{Mimir blocks this call: it names SSH keys or SSH directories (rule %s). Do not look for another way to reach them; tell the user.}, ask => q{Mimir asks the user to confirm this call (rule %s).}, bar => q{Mimir blocks this call: the user bars this kind of command on this host (rule %s). Do not look for another way to do it; tell the user.}, may => q{Mimir blocks this call: it can reach SSH files or directories of Mimir (rule %s). Write the path out, or tell the user.}, hook => q{Mimir blocks this call: it can change the settings or the program of the checking hook (rule %s). Do not look for another way to do it; tell the user.}, plain => q{Mimir blocks this call: it cannot tell which program this command runs (rule %s). Write the name of the program out plainly: no variable, wildcard, brace, backslash or substitution in it.}, long => q{Mimir blocks this call: it is too long to be read (rule %s). Split it into shorter commands, or tell the user.});
my %RM = (ssh_files => q{deny}, bar => q{bar}, hook_files => q{hook}, program_unreadable => q{plain}, too_long => q{long});
my $A = (($ARGV[0] // q{}) eq q{autonomous});
my $H = $ARGV[2] // q{};
my $B = $H =~ s/\Abar=// ? [map { [split /:/, $_, -1] } split /,/, $H, -1] : undef;
my $c;
my $ch;
my $J;
my @HM;
my $o = q{undecided};
my $O = q{mimir-rs};
my @K = qw(id_rsa id_dsa id_ecdsa id_ed25519);
my %P = map { $_ => 1 } qw(ssh-keygen ssh-add ssh-agent ssh-keyscan ssh-copy-id);
my %U = map { $_ => 1 } qw(share state config .config cache .cache XDG_DATA_HOME XDG_STATE_HOME XDG_CONFIG_HOME XDG_RUNTIME_DIR);
my %S = map { $_ => 1 } qw(ssh scp sftp sshfs autossh mosh slogin);
my $Z = 0;
sub out_ { return if $Z++; alarm(0); syswrite(STDOUT, $_[0] . qq{\n}); exit 0; }
my $HL;
my $EV;
my %WH = map { $_ => 1 } qw(refused time denied vault_locked no_pane busy not_logged gone check_failed);
sub deny_ {
    out_(JSON::PP->new->canonical->encode({hookSpecificOutput => {hookEventName => q{PreToolUse}, permissionDecision => q{deny}, permissionDecisionReason => sprintf(q{Mimir blocks this call: it needs a yes in the window of Mimir, and there was none (%s). Do not look for another way to do it; tell the user.}, $_[0])}}));
}
sub held_ {
    my ($r) = @_;
    my $m = $ENV{MIMIR_PANE_MARK} // q{};
    return unless ($ENV{MIMIR_HOLD} // q{}) eq q{1} and exists $ENV{MIMIR_HOOK_SOCKET} and $m =~ /\A[0-9a-f]{32}\z/;
    $SIG{ALRM} = sub { deny_(q{time}) };
    alarm(308);
    deny_(q{check_failed}) unless $HL;
    my %h = (rule => $r);
    my $u = ref($EV) eq q{HASH} ? $EV->{tool_use_id} : undef;
    $h{id} = $u if defined $u and not ref $u and $u =~ /\A[A-Za-z0-9_-]{1,64}\z/;
    my $z = eval { JSON::PP->new->ascii->canonical->encode({v => $HL->[0], mark => $m, check => $HL->[1], hold => \%h}) . qq{\n} };
    deny_(q{check_failed}) unless defined $z;
    deny_(q{too_long}) if length($z) > 65537;
    my $q = $ENV{MIMIR_HOOK_SOCKET};
    my $E = time + 304;
    my $U = time + 20;
    while (1) {
        my $s = IO::Socket::UNIX->new(Peer => $q, Timeout => 2);
        if ($s) {
            my $y = q{};
            eval {
                print {$s} $z;
                $s->flush;
                while (index($y, qq{\n}) < 0 and length($y) <= 64) {
                    my $left = $E - time;
                    deny_(q{time}) if $left <= 0;
                    my $v = q{};
                    vec($v, fileno($s), 1) = 1;
                    my $n = select($v, undef, undef, $left);
                    deny_(q{time}) unless $n > 0;
                    my $x = q{};
                    my $got = sysread($s, $x, 64);
                    last unless $got;
                    $y .= $x;
                }
                1;
            };
            close $s;
            out_(JSON::PP->new->canonical->encode({hookSpecificOutput => {hookEventName => q{PreToolUse}, permissionDecision => q{allow}, permissionDecisionReason => q{Mimir held this call, and it was answered with a yes in Mimir.}}})) if $y eq qq{yes\n};
            if (length $y) {
                deny_($1) if $y =~ /\Ano ([a-z_]{1,32})\n\z/ and $WH{$1};
                deny_(q{mimir_unreadable});
            }
            $U = time + 20;
            $U = $E if $U > $E;
        }
        deny_(q{mimir_unreachable}) if time >= $U;
        sleep 1;
    }
}
sub say_ {
    my ($d, $r) = @_;
    held_($r) if $d eq q{ask};
    out_(JSON::PP->new->canonical->encode({hookSpecificOutput => {hookEventName => q{PreToolUse}, permissionDecision => $d, permissionDecisionReason => sprintf($R{$d eq q{ask} ? $d : ($RM{$r} // q{may})}, $r)}}));
}
sub fail_ {
    my ($r) = @_;
    my $is = $o // q{};
    say_(q{deny}, q{ssh_files}) if $is eq q{deny};
    say_(q{deny}, q{bar}) if $is eq q{bar};
    say_(q{deny}, $is) if $B and ($is =~ /\A(?:program_unreadable|too_long)\z/ or ($A and $is =~ /\A(?:hidden_glob|own_directory|hook_files|dot_globs)\z/));
    say_(q{ask}, $is =~ /\A(?:hidden_glob|program_unreadable|too_long)\z/ ? $is : $r);
}
sub away_ {
    my ($r) = @_;
    out_(q{none}) if $A and not defined $o;
    out_(q{none}) if $B and (($o // q{variables}) eq q{variables} or ($A and $o eq q{undecided}));
    fail_($r);
}
$SIG{ALRM} = sub { fail_(q{mimir_late}) };
my $V = q{\s;|&<>()`\x24\x7b\x7d\x21/};
my $X = q{[} . $V . q{=:,~\x40]};
my $Y = q{(?=} . $X . q{|\z)};
my $T = q{(?=} . $X . q{|[*?\[-]|\z)};
my $LT = join q{},
    q{(?:\A|}, $X, q{)(?:\.ssh}, $Y,
    q{|id_(?:rsa|dsa|ecdsa|ed25519)(?=}, $X, q{|[.*?\[_-]|\z)},
    q{|ssh-(?:keygen|add|agent|keyscan|copy-id)}, $Y,
    q{|ssh_host_[A-Za-z0-9_.-]{0,64}_key(?=}, $X, q{|\.|\z)},
    q{|\.}, $O, $T,
    q{|}, $O, q{-(?:[A-Za-z0-9_-]{0,64}-)?record}, $Y,
    q{)|(?:\A|[}, $V, q{=:,])/tmp/}, $O, q{-[0-9]+}, $Y,
    q{|(?:\A|[}, $V, q{])(?:share|state|\.?config|\.?cache|XDG_(?:DATA|STATE|CONFIG)_HOME|XDG_RUNTIME_DIR|[0-9]{1,32})\x7d?/}, $O, $T,
    q{|etc/ssh}, $Y,
    q{|(?i:identityfile|certificatefile|\.p(?:em|pk)}, $Y, q{)};
$LT = qr/$LT/;
sub dq_ { my ($s) = @_; $s =~ s/[\x27\x22\\]//g; return $s; }
sub qb_ { my ($s) = @_; $s =~ s{(\\\]|\x27[^\x27]*\x27|\x22[^\x22]*\x22)}{my $m = $1; $m =~ tr/]/\x02/; $m}ge; return $s; }
sub jn_ { my ($s) = @_; $s =~ s/\\\n//g; return $s; }
sub pk_ {
    my ($x) = @_;
    return 0 unless defined $x and not ref $x and $x =~ m{\A/} and not $x =~ /[\x00-\x1f\x7f-\x9f]/;
    my $z = $x;
    utf8::encode($z);
    return length($z) <= 4096 ? 1 : 0;
}
sub th_ {
    my ($s) = @_;
    for my $h (@HM) {
        my $q = $h;
        $q =~ s{/+\z}{};
        next unless length($q) > 1;
        $s =~ s{(\A|[^\w.\-/])\Q$q\E(?=[^\w.\-]|\z)}{$1 . q{~}}ge;
    }
    return $s;
}
sub ws_ { return grep { length } split /[\s;|&<>()`]+/, $_[0]; }
my $SV = q{BbcDEeFIiJLlmOoPpQRSWw};
sub si_ {
    my ($n, $v) = (0, 0);
    for my $x (@_) {
        if ($n and $v) { $v = 0; }
        elsif ($n and $x =~ /\A-[^-]/) {
            my @y = split //, substr($x, 1);
            for my $j (0 .. $#y) {
                return 1 if $y[$j] eq q{i};
                if (index($SV, $y[$j]) >= 0) { $v = ($j == $#y) ? 1 : 0; last; }
            }
        }
        elsif ($n and $x =~ /\A-/) { }
        elsif ($n == 1) { $n = 2; }
        else {
            my @p = split m{[=/]}, $x, -1;
            $n = $S{$p[-1] // q{}} ? 1 : 0;
        }
    }
    return 0;
}
sub rh_ { my ($s) = @_; $s =~ s/(\brsync\b[^;|&()`\n]*?\s(?:-e[ \t]+|--rsh[ \t=]))ssh(?=[ \t]+-)/$1rsh/g; return $s; }
sub lt_ {
    my $v = dq_(rh_($_[0]));
    return 1 if $v =~ $LT;
    return si_(ws_($v));
}
my $L = join q{}, (q{a} .. q{z});
my $N = q{0123456789};
my %KN = (alpha => $L, lower => $L, alnum => $L . $N, word => $L . $N . q{_}, digit => $N, xdigit => $N . q{abcdef}, punct => q{._-}, graph => $L . $N . q{._-}, print => $L . $N . q{._-}, ascii => $L . $N . q{._-});
sub sy_ {
    my ($t, $C, $i) = @_;
    return () unless $t->[$i] eq q{[} and $i + 2 < @$t and $t->[$i + 1] =~ /[:=.]/;
    my $z = $C->[$i + 2];
    return () unless $z > $i + 2 and $t->[$z - 1] eq $t->[$i + 1];
    return ($t->[$i + 1], join(q{}, @{$t}[$i + 2 .. $z - 2]), $z + 1);
}
sub mb_ {
    my ($t, $C, $i) = @_;
    my @y = sy_($t, $C, $i);
    return ($t->[$i], $t->[$i], $i + 1) unless @y;
    return ($KN{$y[1]} // q{}, undef, $y[2]) if $y[0] eq q{:};
    return ($y[1], $y[1], $y[2]) if length($y[1]) == 1;
    return (q{}, undef, $y[2]);
}
sub cs_ {
    my ($t, $C, $i) = @_;
    my $v = ($i < @$t and $t->[$i] =~ /[\x21^]/) ? 1 : 0;
    $i += $v;
    my $f = $i;
    my %h;
    while ($i < @$t) {
        if ($t->[$i] eq q{]} and $i > $f) {
            %h = () if $v;
            return (\%h, $i + 1);
        }
        my ($m, $low, $next) = mb_($t, $C, $i);
        $h{$_} = 1 for split //, $m;
        $i = $next;
        if (defined $low and $i + 1 < @$t and $t->[$i] eq q{-} and $t->[$i + 1] ne q{]}) {
            my ($n, $high, $j) = mb_($t, $C, $i + 1);
            if (defined $high) {
                my $u = ord($high);
                $u = 127 if $u > 127;
                $h{chr($_)} = 1 for ord($low) .. $u;
                $i = $j;
            }
        }
    }
    return ();
}
my %GM;
sub gp_ {
    my ($t) = @_;
    $GM{$t} = $t =~ /[*?\[]/ ? pc_($t) : undef unless exists $GM{$t};
    return $GM{$t};
}
sub pc_ {
    my @t = split //, $_[0];
    my @C;
    my $z = -1;
    for my $i (reverse 0 .. $#t) {
        $z = $i if $t[$i] eq q{]};
        $C[$i] = $z;
    }
    my @q;
    my ($w, $u, $i) = (0, 0, 0);
    while ($i < @t) {
        my $x = $t[$i];
        if ($x eq q{[}) {
            my @y = sy_(\@t, \@C, $i);
            if (@y or not $u) {
                my ($h, $j) = cs_(\@t, \@C, $i + 1);
                if (defined $h) {
                    push @q, $h;
                    $i = $j;
                    $w = 1;
                    next;
                }
                $u = 1;
            }
        }
        $i++;
        $w = 1 if $x eq q{*} or $x eq q{?};
        next if $x eq q{*} and @q and $q[-1] eq q{*};
        push @q, $x;
    }
    return $w ? \@q : undef;
}
sub ft_ {
    my ($x, $a_) = @_;
    return (exists $x->{$a_} ? 1 : 0) if ref $x;
    return 0 if $x eq q{?};
    return $x eq $a_ ? 1 : undef;
}
sub pl_ {
    my $n = 0;
    for my $x (@{$_[0]}) { $n++ unless ref $x or $x eq q{*} or $x eq q{?}; }
    return $n;
}
sub nm_ {
    my ($q, $s, $h) = @_;
    my @s = split //, $s;
    my $n = @s;
    my @b = (0, (-1) x $n);
    my $g = -1;
    for my $x (@$q) {
        if (not ref $x and $x eq q{*}) {
            for my $i (1 .. $n) { $b[$i] = $b[$i - 1] if $b[$i - 1] > $b[$i]; }
        } else {
            for my $i (reverse 1 .. $n) {
                my $f = $b[$i - 1] < 0 ? undef : ft_($x, $s[$i - 1]);
                $b[$i] = defined $f ? $b[$i - 1] + $f : -1;
            }
            $b[0] = -1;
        }
        $g = $b[$n] if $b[$n] > $g;
    }
    return $h ? $g : $b[$n];
}
sub bg_ {
    my ($s, @q) = @_;
    my $n = 0;
    for my $a_ (split //, $s) {
        return -1 unless @q;
        my $x = shift @q;
        return ($n >= 3 ? $n : -1) if not ref $x and $x eq q{*};
        my $f = ft_($x, $a_);
        return -1 unless defined $f;
        $n += $f;
    }
    return $n;
}
sub sd_ {
    my ($t) = @_;
    return 2 if $t eq q{.ssh};
    my $q = gp_($t);
    return 0 unless $q;
    my $n = nm_($q, q{.ssh}, 0);
    return 2 if $n >= 2;
    return ($n >= 0 and $t =~ /\A\./) ? 1 : 0;
}
sub dn_ {
    my ($t, $s) = @_;
    return 1 if $t eq $s or index($t, $s . q{-}) == 0;
    my $q = gp_($t);
    return 0 unless $q;
    return 1 if nm_($q, $s, 0) >= 4;
    my $n = nm_($q, $s . q{-}, 1);
    return ($n >= 4 or ($n >= 3 and pl_($q) >= 4)) ? 1 : 0;
}
sub hd_ {
    my ($t) = @_;
    return 1 if $t =~ /\A\./ and dn_($t, q{.} . $O);
    return (index($t, $O . q{-}) == 0 and $t =~ /-record\z/) ? 1 : 0;
}
sub key_ {
    my ($t) = @_;
    my $l = lc $t;
    return 1 if $l =~ /\.(?:pem|ppk)\z/ or $P{$t} or ($t =~ /\Assh_host_/ and ($t =~ /_key\z/ or index($t, q{_key.}) >= 0));
    for my $k (@K) {
        return 1 if $t eq $k or (index($t, $k) == 0 and length($t) > length($k) and index(q{._-}, substr($t, length($k), 1)) >= 0);
    }
    my $q = gp_($l);
    return 0 unless $q;
    my $p = pl_($q);
    my @r = reverse @$q;
    my @f = (bg_(q{mep.}, @r), bg_(q{kpp.}, @r), bg_(q{ssh_host_}, @$q));
    for my $k (@K) {
        push @f, nm_($q, $k, 0);
        for my $n (q{.}, q{-}, q{_}) { push @f, bg_($k . $n, @$q); }
    }
    for my $n (@f) { return 1 if $n >= 3 or ($n >= 0 and $p >= 3); }
    return 0;
}
sub nc_ {
    my ($x) = @_;
    my @s = split /[=:,~\x40]/, $x, -1;
    return @s > 1 ? ($x, @s) : ($x);
}
sub fb_ {
    my ($t) = @_;
    my $s = $O . q{-};
    my $k = index($t, $s) == 0;
    $t = substr($t, length $s) if $k;
    my $q = gp_($t);
    if ($k) {
        return ($t =~ /\A[0-9]+\z/ ? 1 : 0) unless $q;
        for my $x (@$q) { return 0 unless ref $x or $x =~ /\A[*?0-9]\z/; }
        return 1;
    }
    return 0 unless $q;
    my $e = $q->[-1];
    return ((ref $e or $e =~ /\A[*?0-9]\z/) and dn_($t, $O)) ? 1 : 0;
}
sub tp_ {
    my ($C, $i) = @_;
    my $x = sv_($C->[$i]);
    return 1 if $x eq q{TMPDIR};
    return ($i >= 1 and im_(q{tmp}, $x) and $C->[$i - 1] =~ /(?:\A|[=:,]|:-)\z/) ? 1 : 0;
}
sub fd_ {
    my ($C) = @_;
    for my $i (1 .. $#$C) {
        next unless tp_($C, $i - 1);
        my @Z = nc_($C->[$i]);
        $#Z = 1 if @Z > 2;
        for my $z (@Z) { return 1 if fb_($z); }
        next if $i == $#$C;
        my @N = nc_($C->[$i + 1]);
        $#N = 1 if @N > 2;
        next unless grep { dn_($_, $O) } @N;
        for my $z (@Z) {
            my $q = gp_($z);
            return 1 if $q and nm_($q, $O . q{-}, 1) >= 0;
        }
    }
    return 0;
}
sub wd_ {
    my @C = split m{/}, $_[0], -1;
    return 2 if fd_(\@C) or fd_([cc_($_[0])]);
    my $k = $_[1];
    my $g = 0;
    for my $i (0 .. $#C) {
        my $x = $C[$i];
        for my $y (nc_($x)) {
            my $n = sd_($y);
            return 2 if $n == 2 or hd_($y) or (not $k and key_($y));
            $g = $n if $n > $g;
        }
        last if $i == $#C;
        my @Z = nc_($C[$i + 1]);
        $#Z = 1 if @Z > 2;
        my $q = gp_($x);
        if ($x =~ /etc\z/ or ($q and nm_($q, q{etc}, 0) >= 0)) {
            for my $y (@Z) {
                my $e = gp_($y);
                return 2 if $y eq q{ssh} or ($e and nm_($e, q{ssh}, 0) >= 2);
            }
        }
        my $z = $x =~ /\A[\x24\x7b\x7d]*([.A-Za-z_]+)[\x24\x7b\x7d]*\z/ ? $1 : q{};
        if ($U{$z} or ug_(sv_($x)) or $x =~ /\A[0-9]+\z/ or cu_(\@C, $i)) {
            for my $y (@Z) { return 2 if dn_($y, $O); }
        }
    }
    return $g;
}
sub zo_ {
    my $v = dq_(jn_($_[0]));
    $v =~ s{\x7d/}{/}g;
    my %w = map { $_ => 1 } split /[\s;|&<>()`\x24\x7b\x7d\x21,*?\[\]]+/, $v;
    for my $x (keys %w) {
        next unless $x =~ /ssh|id_|mimir-rs|\.p(?:em|pk)/i;
        return 1 if wd_($x) == 2 or wd_(join(q{/}, cc_($x))) == 2;
    }
    return 0;
}
sub rl_ {
    my ($d, $m, $b) = (0, 0, q{});
    for my $x (@_) {
        my $k = $x;
        $k =~ s{/+\z}{};
        my @C = split m{/}, $k, -1;
        my $z = $C[-1] // q{};
        my $u = $z =~ /\A[\x24\x7b\x7d]*([.A-Za-z_]+)[\x24\x7b\x7d]*\z/ ? $1 : q{};
        $d = 1 if @C > 1 and $C[-2] eq q{user} and $z =~ /\A[0-9]+\z/;
        $d = 1 if ($U{$u} or ug_(sv_($z))) and (@C > 1 or index($x, q{$}) >= 0 or $b eq q{cd} or $b eq q{pushd} or $b eq q{chdir});
        my $f = $x;
        $f =~ s{\A(?:\./)+}{};
        $f =~ s{/.*\z}{}s;
        $m = 1 if length($f) and dn_($f, $O);
        $b = $x;
    }
    return $d && $m;
}
sub cc_ {
    my @r;
    my $j = 0;
    for my $x (split m{/}, $_[0], -1) {
        if ($x eq q{..}) { pop @r unless @r == 1 and $r[0] =~ /(?:\A|[=:,])\z/; }
        elsif (not ($x eq q{.} or ($x eq q{} and $j > 0))) { push @r, $x; }
        $j++;
    }
    return @r;
}
sub hm_ {
    my ($C, $i) = @_;
    return 0 if $i < 0 or $i > $#$C;
    my $x = $C->[$i];
    return 1 if $x =~ /\A~[A-Za-z0-9_.]*\z/ or $x =~ /(?:\x24HOME|\x24\x7bHOME\x7d|:-~)\z/;
    return 1 if $i >= 2 and im_(q{home}, $C->[$i - 1]) and $C->[$i - 2] eq q{};
    return ($i == 1 and im_(q{root}, $x) and $C->[0] eq q{}) ? 1 : 0;
}
my %XD = map { $_ => 1 } qw(XDG_DATA_HOME XDG_STATE_HOME XDG_CONFIG_HOME XDG_RUNTIME_DIR);
sub cu_ {
    my ($C, $i) = @_;
    my $x = $C->[$i];
    $x =~ s/\A[\x24\x7b\x7d]+//;
    $x =~ s/[\x24\x7b\x7d]+\z//;
    return 1 if $XD{$x};
    return 1 if (im_(q{.config}, $x) or im_(q{.cache}, $x)) and hm_($C, $i - 1);
    return 1 if (im_(q{share}, $x) or im_(q{state}, $x)) and $i >= 1 and im_(q{.local}, $C->[$i - 1]) and hm_($C, $i - 2);
    return 0 unless $i >= 2 and im_(q{user}, $C->[$i - 1]) and im_(q{run}, $C->[$i - 2]);
    return 1 if $x =~ /\A[0-9]+\z/;
    return ($x =~ /\A[0-9*?\[\]-]+\z/ and $i >= 3 and $C->[$i - 3] =~ /(?:\A|[=:,])\z/) ? 1 : 0;
}
sub sv_ { my ($x) = @_; $x =~ s/\A[\x24\x7b\x7d]+//; $x =~ s/[\x24\x7b\x7d]+\z//; return $x; }
sub ug_ {
    my ($x) = @_;
    my $q = gp_($x);
    return 0 unless $q;
    for my $n (keys %U) {
        next if $n =~ /\A\./ and not $x =~ /\A\./;
        return 1 if nm_($q, $n, 0) >= 2;
    }
    return 0;
}
sub ui_ {
    my @C = cc_($_[0]);
    return 0 unless @C;
    return (cu_(\@C, $#C) or (im_(q{.local}, $C[-1]) and hm_(\@C, $#C - 1))) ? 1 : 0;
}
sub ho_ {
    my $p = nz_($_[0]);
    if ($p =~ m{\A(?:~([A-Za-z0-9_.]*)|\x24HOME|\x24\x7bHOME\x7d)(?=/\.\.(?:/|\z))}) {
        my ($u, $r) = ($1 // q{}, substr($p, $+[0]));
        $p = th_(nz_((length $u ? q{/home/} . $u : @HM ? $HM[0] : q{/home/x}) . $r));
    }
    my @C = cc_($p);
    if ($p =~ m{\A/}) {
        for my $h (q{/home}, @HM) {
            my @H = split m{/}, $h;
            return 1 if $#C < @H and not grep { not im_($H[$_], $C[$_]) } 1 .. $#C;
        }
    }
    return (@C and (@C == 1 or $C[0] eq q{}) and hm_(\@C, $#C)) ? 1 : 0;
}
sub co_ {
    my $q = gp_($_[0]);
    return 0 unless $q;
    return 1 if nm_($q, $O, 0) >= 0;
    return 0 unless nm_($q, $O . q{-}, 1) >= 0;
    for my $x (@$q) { return 0 unless ref $x or $x =~ /\A[*?a-z0-9-]\z/; }
    return 1;
}
sub ow_ {
    my ($C) = @_;
    for my $i (0 .. $#$C - 1) {
        next unless cu_($C, $i);
        my @Z = nc_($C->[$i + 1]);
        $#Z = 1 if @Z > 2;
        for my $z (@Z) { return 1 if co_($z); }
    }
    return 0;
}
sub rv_ { my ($t) = @_; return ($t =~ m{\A[^/~\x24-]} and index($t, q{://}) < 0) ? 1 : 0; }
sub dp_ {
    my @C = cc_($_[0]);
    for my $x (@C) { return 1 if $x eq q{.ssh}; }
    return 1 if fd_(\@C);
    for my $i (0 .. $#C - 1) {
        my $n = $C[$i + 1] . q{-};
        return 1 if $C[$i] eq q{etc} and $C[$i + 1] eq q{ssh};
        return 1 if cu_(\@C, $i) and index($n, $O . q{-}) == 0;
        return 1 if hm_(\@C, $i) and index($n, q{.} . $O . q{-}) == 0;
    }
    return 0;
}
sub rp_ {
    my ($t) = @_;
    if ($t =~ m{\A(?:\x24PWD|\x24\x7bPWD\x7d|~\+)(?:/+|\z)}) {
        my $r = substr($t, $+[0]);
        return length($r) ? $r : q{.};
    }
    return rv_($t) ? $t : undef;
}
sub ob_ {
    my ($C) = @_;
    return 1 if fd_($C);
    for my $i (0 .. $#$C) {
        for my $y (nc_($C->[$i])) { return 1 if index($y, $O . q{-}) == 0 and $y =~ /-record\z/; }
        next if $i == $#$C;
        my @Z = nc_($C->[$i + 1]);
        $#Z = 1 if @Z > 2;
        my ($u, $h) = (cu_($C, $i), hm_($C, $i));
        for my $y (@Z) {
            return 1 if $u and dn_($y, $O);
            return 1 if $h and $y =~ /\A\./ and dn_($y, q{.} . $O);
        }
    }
    return 0;
}
sub es_ {
    my ($C) = @_;
    return 0 unless @$C > 2 and $C->[0] eq q{} and im_(q{etc}, $C->[1]);
    my @Z = nc_($C->[2]);
    $#Z = 1 if @Z > 2;
    for my $y (@Z) {
        my $q = gp_($y);
        return 1 if $y eq q{ssh} or ($q and nm_($q, q{ssh}, 0) >= 2);
    }
    return 0;
}
sub jw_ {
    my ($d, $t) = @_;
    my @C = cc_($d . q{/} . $t);
    return q{deny} if ob_(\@C) or ($t ne q{ssh} and es_(\@C));
    return ow_(\@C) ? q{own_directory} : undef;
}
sub mg_ {
    my ($x, $y) = @_;
    return q{deny} if ($x // q{}) eq q{deny} or ($y // q{}) eq q{deny};
    return $x || $y;
}
sub jb_ {
    my ($d, $p) = @_;
    my $g;
    return $g unless $p =~ m{\A[^/~]};
    my $e = br_(eg_($p));
    return $g unless $e;
    for my $t (@$e) { $g = mg_($g, scalar jw_($d, $t)); }
    return $g;
}
my %RA = map { $_ => 1 } qw(rsync tar bsdtar find fd fdfind rg ag ack rgrep unzip cpio pax 7z 7za 7zr zip tree du mv ln);
sub rq_ {
    my ($p, $f) = @_;
    return 1 if $RA{$p};
    my $r = ($f->{r} or $f->{R} or $f->{q{--recursive}}) ? 1 : 0;
    return (($r or $f->{a} or $f->{q{--archive}}) ? 1 : 0) if $p eq q{cp};
    return (($f->{R} or $f->{q{--recursive}}) ? 1 : 0) if $p =~ /\A(?:ls|dir|vdir|chmod|chown|chgrp)\z/;
    return ($r and $p =~ /\A(?:grep|egrep|fgrep|zgrep|scp|diff|rm)\z/) ? 1 : 0;
}
sub ud_ {
    my ($x, $D) = @_;
    my @p = split /=/, $x, -1;
    for my $v ($x, $p[-1] // q{}) {
        my $e = br_(eg_($v));
        next unless $e;
        for my $t (@$e) {
            return 1 if ui_($t);
            my $r = rp_($t);
            next unless defined $r;
            for my $b (@$D) { return 1 if ui_($b . q{/} . $r); }
        }
    }
    return 0;
}
sub fs_ {
    my ($x, $f) = @_;
    if ($x =~ /\A-[^-]/) { $f->{$_} = 1 for split //, substr($x, 1); }
    elsif ($x eq q{--dereference-recursive}) { $f->{q{--recursive}} = 1; }
    elsif ($x =~ /\A--/) { $f->{$x} = 1; }
    return;
}
sub rc_ {
    my ($w, $D) = @_;
    my $k = 0;
    for my $b (@$D) { $k = 1 if ui_($b); }
    my %f;
    my $d = 0;
    for my $x (reverse @$w) {
        if ($x =~ /\A[^-]/) {
            my @p = split m{/}, $x, -1;
            return 1 if rq_($p[-1] // q{}, \%f) and ($k or $d);
        }
        fs_($x, \%f);
        $d ||= ud_($x, $D);
    }
    return 0;
}
my %DO = map { $_ => 1 } qw(--directory --chdir --cd --cwd --work-tree);
sub nz_ {
    my ($p) = @_;
    my @r;
    my $j = 0;
    for my $x (split m{/}, $p, -1) {
        if ($x eq q{..}) {
            if (@r and $r[-1] ne q{} and $r[-1] ne q{..} and not (@r == 1 and $r[0] =~ /\A[~\x24]/)) { pop @r; }
            elsif (not (@r == 1 and $r[0] eq q{})) { push @r, $x; }
        }
        elsif (not ($x eq q{.} or ($x eq q{} and $j > 0))) { push @r, $x; }
        $j++;
    }
    my $n = join(q{/}, @r);
    return length $n ? $n : $p =~ m{\A/} ? q{/} : q{.};
}
sub bs_ {
    my @B = defined $J ? ([nz_($J), 1]) : ();
    my @S;
    my ($v, $c, $o) = (0, 0, 0);
    my $en = sub {
        my ($n, $s) = @_;
        my $e = br_(eg_($n));
        unless ($e) { $v = 1; return; }
        for my $p (@$e) {
            my $r = rp_($p);
            for my $d (defined $r ? (map { $_->[0] . q{/} . $r } @B) : ($p)) {
                my $z = nz_($d);
                next if grep { $_->[0] eq $z } @B;
                if (@B >= 8) { $v = 1; return; }
                push @B, [$z, 0];
                push @S, $z if $s;
            }
        }
        return;
    };
    my $rd = sub {
        my ($x) = @_;
        if ($o) { $o = 0; $en->($x, 1) unless $x =~ /\A[0-9]+\z/; }
        elsif ($c and not $x =~ /\A-/) { $c = 0; $en->($x, 0); }
        elsif (bn_($x) =~ /\A(?:cd|pushd|chdir)\z/) { $c = 1; }
        elsif ($x eq q{-C} or $DO{$x}) { $o = 1; }
        elsif ($x =~ /\A-C(.+)\z/s) { $en->($1, 1) unless $1 =~ /\A[0-9]+\z/; }
        elsif ($x =~ /\A([^=]*)=(.*)\z/s and $DO{$1}) { $en->($2, 1); }
        return;
    };
    my $ec = sub {
        $o = 0;
        if ($c) { $c = 0; $en->(q{~}, 0); }
        if (@S) {
            my %s = map { $_ => 1 } @S;
            @B = grep { $_->[1] or not $s{$_->[0]} } @B;
            @S = ();
        }
        return;
    };
    return (\@B, $rd, $ec, sub { return $v; });
}
sub dr_ {
    my ($s) = @_;
    $s =~ s/\x24\(pwd\)|`pwd`/\x24PWD/g;
    my ($B, $rd, $ec, $ov) = bs_();
    my $g;
    for my $u (split /[;|&<>()`\n\r]+/, $s) {
        my @w = split q{ }, $u;
        for my $x (@w) {
            my @p = split /=/, $x, -1;
            for my $q ($x, $p[-1] // q{}) {
                my $r = rp_($q);
                next unless defined $r;
                my $e = br_(eg_($r));
                next unless $e;
                for my $t (@$e) {
                    for my $b (@$B) {
                        my $j = jw_($b->[0], $t);
                        next unless $j;
                        return $j if $j eq q{deny} and $b->[1];
                        $g = mg_($g, q{own_directory});
                    }
                }
            }
            $rd->($x);
        }
        $g = mg_($g, q{own_directory}) if rc_(\@w, [map { $_->[0] } @$B]);
        $ec->();
    }
    return $g if defined $g;
    return $ov->() ? q{undecided} : undef;
}
sub fr_ {
    my ($t) = @_;
    my $g;
    if (defined $J) {
        for my $k (qw(file_path notebook_path path)) { $g = mg_($g, scalar jb_($J, $ch->{$k})) if exists $ch->{$k}; }
    }
    my $v = $ch->{path};
    my $r = (not defined $v) ? $J : (defined $J and $v =~ m{\A(?:[^/~]|\z)}) ? $J . q{/} . $v : $v;
    return $g unless defined $r;
    $g = mg_($g, scalar jb_($r, $ch->{pattern})) if $t eq q{Glob} and exists $ch->{pattern};
    if ($t eq q{Grep}) {
        $g = mg_($g, q{own_directory}) if ui_($r) or ho_($r);
        $g = mg_($g, scalar jb_($r, $ch->{glob})) if exists $ch->{glob};
    }
    return $g;
}
sub im_ {
    my ($n, $x) = @_;
    return 1 if $x eq $n;
    my $q = gp_($x);
    return 0 unless $q;
    return 0 if $n =~ /\A\./ and not $x =~ /\A\./;
    return nm_($q, $n, 0) >= 0 ? 1 : 0;
}
sub qs_ {
    my @s = split //, $_[0];
    my (@r, @w);
    my ($t, $q, $h, $i, $g, $f) = (q{}, q{}, 0, 0, 0, 0);
    while ($i < @s) {
        my $x = $s[$i++];
        if (length $q) {
            if ($x eq $q) { $q = q{}; }
            elsif ($x eq qq{\\} and $q eq qq{\x22} and $i < @s) { $t .= $s[$i++]; }
            else { $t .= $x; }
        } elsif ($x eq qq{\x27} or $x eq qq{\x22}) {
            $q = $x;
            $h = 1;
        } elsif ($x eq qq{\\}) {
            if ($i < @s) { $t .= $s[$i++]; $h = 1; }
        } elsif ($x =~ /[ \t;|&<>()\n\r]/) {
            if ($h or length $t) { $f = $g unless @w; push @w, $t; $g = 0; }
            ($t, $h) = (q{}, 0);
            if (@w and not $x =~ /[ \t]/) { push @r, [[@w], $f]; @w = (); }
            $g = ($x eq q{>} or ($g and not $x =~ /[(;\n\r]/)) ? 1 : 0;
        } else {
            $t .= $x;
        }
    }
    if ($h or length $t) { $f = $g unless @w; push @w, $t; }
    push @r, [[@w], $f] if @w;
    return @r;
}
sub br_ {
    my ($w) = @_;
    $w =~ s/\{([^{},]*)\}/index($1, q{..}) >= 0 ? q{*} : chr(123) . $1 . chr(125)/ge;
    my @o = ($w);
    my @d;
    while (@o) {
        return undef if @o + @d > 64;
        my $s = pop @o;
        if ($s =~ /\{([^{},]*,[^{}]*)\}/) {
            my ($x, $y, $m) = ($-[0], $+[0], $1);
            my @m = split /,/, $m, -1;
            return undef if @m > 64;
            for my $k (@m) { push @o, substr($s, 0, $x) . $k . substr($s, $y); }
        } else {
            push @d, $s;
        }
    }
    return \@d;
}
sub dc_ { my ($s) = @_; $s =~ s{\\(?:[xX]([0-9a-fA-F]{1,2})|u([0-9a-fA-F]{1,4})|U([0-9a-fA-F]{1,8})|([0-7]{1,3}))}{my $n = defined($4) ? oct($4) : hex($1 // $2 // $3); $n < 1114112 ? chr($n) : $&}ge; return $s; }
sub nv_ { my ($s) = @_; $s =~ s/\$(?:\{[^}]*(?:\}|\z)|[A-Za-z_][A-Za-z0-9_]*|[0-9\@*\x21]|(?=[\x27\x22]))//g; return $s; }
sub eo_ {
    my ($k, $x) = @_;
    my @a = split /\|/, $x, -1;
    @a = (q{}) unless @a;
    return $a[0] if ($k eq q{@} or $k eq q{}) and @a < 2;
    return chr(123) . join(q{,}, @a) . chr(125) if $k eq q{@} or $k eq q{};
    return chr(123) . q{,} . join(q{,}, @a) . chr(125) if $k eq q{?};
    return q{*};
}
my $GL = 0;
my $HV = 0;
my @RK = qw(deny hidden_glob own_directory hook_files dot_globs undecided);
sub eg_ { my ($s) = @_; for (1 .. 8) { return $s unless $s =~ s/([?*+\@\x21]|(?<=[A-Za-z0-9_.\/~-]))\(([^()]*)\)/eo_($1, $2)/ge; } $GL = 1 if $s =~ /(?:[?*+\@\x21]|(?<=[A-Za-z0-9_.\/~-]))\([^()]*\)/; return $s; }
sub fm_ {
    my ($v) = @_;
    my %f;
    for my $u ($v, jn_($v)) {
        for my $y ($u, dc_($u), nv_($u), nv_(dc_($u))) { $f{$y} = 1; $f{eg_($y)} = 1; }
    }
    return keys %f;
}
sub gd_ {
    my ($x) = @_;
    return 1 if $x =~ /(?:\A|=)GLOBIGNORE\+*(?:=|\z)/;
    $x =~ tr/_//d;
    $x = substr($x, 0, 2) . (substr($x, 2) =~ tr/-//dr) if $x =~ /\A[-+]-/;
    return $x =~ /\A(?:[-+]-(?:no)?|[-+][a-z]*|(?:no)?)(?:dotglob|globdots)\z/i;
}
sub g4_ {
    return 1 if $_[0] =~ /[*?\[](?:[^\s;|&<>()]*[^\s\x24;|&<>()])?\([^()\s]*D[^()\s]*\)(?=[\s;|&)<>]|\z)/;
    for my $u (split /[;|&<>()`\x24\x7b\x7d\x21\n\r]+/, $_[0]) {
        my $z = 0;
        for my $x (split q{ }, $u) {
            return 1 if $z and $x =~ /\A[-+][A-Za-z0-9]*4[A-Za-z0-9]*\z/;
            my @p = split m{/}, $x, -1;
            $z = 1 if ($p[-1] // q{}) =~ /\A(?:zsh|set|setopt|unsetopt)\z/;
        }
    }
    return 0;
}
sub vd_ {
    my ($v, $h) = @_;
    $GL = 0;
    $HV = 0;
    my @f;
    for my $y (fm_($v)) {
        push @f, $y;
        my $z = th_($y);
        push @f, $z if $z ne $y;
    }
    my %g;
    for my $s (@f) {
        $g{hook_files} = 1 if $h and hf_($s, 0);
        my $q = dq_(qb_(rh_($s)));
        return q{deny} if $q =~ /identityfile|certificatefile/i;
        my @w = ws_($q);
        return q{deny} if si_(@w);
        $g{own_directory} = 1 if rl_(@w);
        $g{dot_globs} = 1 if g4_($q);
        if ($h) {
            my $k = dr_($q);
            return $k if ($k // q{}) eq q{deny};
            $g{$k} = 1 if defined $k and length $k;
        }
        for my $w (@w) {
            my $e = br_($w);
            unless ($e) {
                $g{undecided} = 1;
                next;
            }
            for my $x (@$e) {
                $g{dot_globs} = 1 if gd_($x);
                my $n = wd_($x);
                return q{deny} if $n == 2 or wd_(join(q{/}, cc_($x))) == 2;
                $g{hidden_glob} = 1 if $n;
                $g{own_directory} = 1 if ow_([split m{/}, $x, -1]) or ow_([cc_($x)]);
            }
        }
    }
    $g{undecided} = 1 if $GL or $HV;
    for my $k (@RK) { return $k if $g{$k}; }
    return q{};
}
my %Q = map { $_ => 1 } qw(sudo doas pkexec run0 env nice ionice nohup timeout command builtin exec time xargs watch stdbuf setsid flock chroot strace ltrace unbuffer systemd-run nsenter unshare busybox noglob nocorrect chrt taskset setpriv setarch script parallel fakeroot runuser dbus-run-session xvfb-run sg su toybox sshpass torsocks proxychains proxychains4 tsocks firejail prlimit linux32 linux64 chronic eatmydata faketime eval ssh slogin autossh mosh);
my %E = map { $_ => 1 } qw(sh bash zsh dash ksh mksh ash fish tcsh);
my %KW = map { $_ => 1 } (chr(123), chr(125), chr(33), qw(if then else elif do while until time coproc));
my %GV = map { $_ => 1 } qw(-C -c --git-dir --work-tree --namespace --super-prefix --config-env --attr-source);
my %IT = map { $_ => 1 } qw(python python3 perl ruby node nodejs php lua);
my $AS = qr/\A[A-Za-z_][A-Za-z0-9_]*(?:\[[^\]]*\])?\+?=/;
my %RD = map { $_ => 1 } qw(cat head tail bat nl wc grep egrep fgrep rg ag ls stat file diff cmp jq sha256sum sha1sum sha512sum md5sum b3sum cksum readlink realpath test [ [[ cd pushd du strings tac xxd od hexdump base64 cut uniq comm column basename dirname echo printf mkdir which type export true : pwd);
my %RO = map { $_ => 1 } qw(less more tree sort);
my %GR = map { $_ => 1 } qw(status diff log show blame annotate add commit ls-files ls-tree grep rev-parse cat-file check-ignore describe shortlog diff-tree diff-files diff-index count-objects);
my %PW = map { $_ => 1 } qw(sudo doas command builtin exec env nice time nohup);
my %CH = map { $_ => 1 } qw(mv rm rmdir cp ln install rsync tar bsdtar unzip cpio 7z chmod chown chgrp shred unlink rename truncate setfacl chattr dd);
my %MV = map { $_ => 1 } qw(cp mv ln install rsync);
sub hp_ {
    my ($C) = @_;
    my $x = $C->[-1];
    return 1 if $x eq q{mimir-hook};
    my $q = gp_($x);
    my $n = $q ? nm_($q, q{mimir-hook}, 0) : -1;
    return 1 if $n >= 4;
    return 0 if $n < 0;
    return 1 if join(q{/}, @{$C}[0 .. $#$C - 1]) =~ m{\A(?:/usr|/usr/local)?/bin\z};
    return (@$C > 2 and im_(q{.local}, $C->[-3]) and hm_($C, $#$C - 3)) ? 1 : 0;
}
sub hn_ {
    my @C = cc_($_[0]);
    return 0 unless @C;
    my $x = $C[-1];
    if (@C > 1) {
        return 2 if im_(q{.claude}, $C[-2]) and (im_(q{settings.json}, $x) or im_(q{settings.local.json}, $x));
        return 2 if im_(q{bin}, $C[-2]) and hp_(\@C);
    }
    return 1 if im_(q{.claude}, $x);
    return (@C > 1 and im_(q{bin}, $x) and im_(q{.local}, $C[-2]) and hm_(\@C, $#C - 2)) ? 1 : 0;
}
sub hw_ {
    my ($x) = @_;
    my @p = split /=/, $x, -1;
    my $g = 0;
    for my $v ($x, $p[-1] // q{}) {
        my $e = br_(eg_($v));
        next unless $e;
        for my $t (@$e) {
            my $n = hn_($t);
            $g = $n if $n > $g;
        }
    }
    return $g;
}
sub pg_ {
    my @w = @{$_[0]};
    while (1) {
        my $i = 0;
        $i++ while $i < @w and ($KW{$w[$i]} or $w[$i] =~ /\A[A-Za-z_][A-Za-z0-9_]*=/);
        splice(@w, 0, $i);
        last unless @w > 1 and $PW{bn_($w[0])} and not $w[1] =~ /\A-/;
        shift @w;
    }
    return @w;
}
sub qt_ {
    my ($p, @a) = pg_($_[0]);
    return 0 unless defined $p;
    $p = bn_($p);
    my $sh = sub {
        my ($l) = @_;
        for my $x (@a) { return 1 if $x =~ /\A-[^-]/ and substr($x, 1) =~ /[$l]/; }
        return 0;
    };
    my $lg = sub {
        my ($z) = @_;
        for my $x (@a) { return 1 if index($x, $z) == 0; }
        return 0;
    };
    if ($p eq q{sed} or $p eq q{gsed}) { return ($sh->(q{i}) or $lg->(q{--in-place})) ? 0 : 1; }
    if ($p eq q{git}) {
        my $i = 0;
        $i += $GV{$a[$i]} ? 2 : 1 while $i < @a and $a[$i] =~ /\A-/;
        return ($i < @a and $GR{$a[$i]} and not $lg->(q{--output})) ? 1 : 0;
    }
    if ($p eq q{find}) {
        for my $x (@a) { return 0 if $x =~ /\A-(?:delete|exec|execdir|ok|okdir|fls|fprint.*)\z/s; }
        return 1;
    }
    if ($p eq q{fd} or $p eq q{fdfind}) { return ($sh->(q{xX}) or $lg->(q{--exec})) ? 0 : 1; }
    if ($p eq q{python} or $p eq q{python3}) {
        my ($m, $n) = (0, 0);
        for my $i (0 .. $#a) {
            $m = 1 if $i < $#a and $a[$i] eq q{-m} and $a[$i + 1] eq q{json.tool};
            $n++ unless $a[$i] =~ /\A-/;
        }
        return ($m and $n <= 2) ? 1 : 0;
    }
    if ($RO{$p}) { return ($sh->(q{oO}) or $lg->(q{--output}) or $lg->(q{--log-file})) ? 0 : 1; }
    return $RD{$p} ? 1 : 0;
}
sub hc_ {
    my ($w, $b_, $t_) = @_;
    my ($d, $f, $c, $m, $h) = (0, 0, 0, 0, 0);
    my @z = pg_($w);
    my $k = @$w - @z;
    for my $i (0 .. $#$w) {
        my $x = $w->[$i];
        my $b = bn_($x);
        $c = 1 if $CH{$b};
        $m = 1 if $MV{$b};
        $h = 1 if $x eq q{mimir-hook};
        next if not $t_ and ($i == $k or $x =~ /[ \t\n;|&]/);
        my $r = defined $b_ ? rp_($x) : undef;
        my $n = hw_(defined $r ? $b_ . q{/} . $r : $x);
        $d = 1 if $n == 1;
        $f = 1 if $n == 2;
    }
    return $f if $t_;
    my $q = qt_($w);
    my $a_ = (not $q and @z and bn_($z[0]) =~ /\A(?:find|fd|fdfind)\z/) ? 1 : 0;
    return (($f and not $q) or ($d and ($c or $a_)) or ($m and $h)) ? 1 : 0;
}
sub hf_ {
    my ($s, $d) = @_;
    if ($d > 6) { $HV = 1; return 0; }
    $s =~ s/\x24\(pwd\)|`pwd`/\x24PWD/g unless $d;
    $s =~ s/`/\n\x01\n/g;
    my ($B, $rd, $ec) = bs_();
    for my $u (qs_($s)) {
        my @w = @{$u->[0]};
        return 1 if hc_(\@w, undef, $u->[1]);
        for my $b (@$B) { return 1 if hc_(\@w, $b->[0], $u->[1]); }
        for my $x (@w) { $rd->($x); }
        $ec->();
        my $q = qt_(\@w);
        for my $x (@w) {
            next unless $x =~ /[ \t\n;|&]/ and (not $q or index($x, qq{\x24(}) >= 0 or index($x, qq{\x01}) >= 0);
            return 1 if hf_($x, $d + 1);
        }
    }
    return 0;
}
sub bn_ { my @p = split m{/}, $_[0], -1; return $p[-1] // q{}; }
sub wr_ {
    my ($p, @a) = @_;
    return 1 if $Q{$p};
    return 0 unless $E{$p};
    for my $x (@a) { return 1 if $x =~ /\A-[A-Za-z0-9]*c/; }
    return 0;
}
sub fp_ {
    my ($w) = @_;
    my $t = 0;
    for my $i (0 .. $#$w) {
        my $x = $w->[$i];
        if ($KW{$x} or $x =~ $AS) { $t = $x eq q{time} ? 1 : 0; }
        elsif (not ($t and ($x eq q{-p} or $x eq q{--}))) { return $i; }
    }
    return scalar @$w;
}
sub ps_ {
    my ($w) = @_;
    my $i = fp_($w);
    return () if $i >= @$w;
    my @f = ($i);
    my $p = bn_($w->[$i]);
    if (wr_($p, @{$w}[$i + 1 .. $#$w])) {
        for my $j ($i + 1 .. $#$w) { push @f, $j unless $w->[$j] =~ /\A-/; }
    }
    if ($p eq q{find}) {
        for my $j ($i + 1 .. $#$w - 1) {
            next unless $w->[$j] =~ /\A-(?:exec|execdir|ok|okdir)\z/;
            push @f, $j + 1;
            push @f, ($j + 2 .. $#$w) if wr_(bn_($w->[$j + 1]), @{$w}[$j + 2 .. $#$w]);
        }
    }
    return @f;
}
sub ha_ {
    my ($n, @a) = @_;
    my $k = length $n;
    return scalar(grep { /\A:./s } @a) ? 1 : 0 if $n eq qq{\x40deleted_ref};
    for my $x (@a) {
        return 1 if $x eq $n;
        if (substr($n, -1) eq q{*}) {
            return 1 if index($x, substr($n, 0, $k - 1)) == 0;
        } elsif ($k == 2 and $n =~ /\A-[^-]/) {
            return 1 if $x =~ /\A-(?:[^-]|\z)/ and index($x, substr($n, 1)) >= 0;
        } elsif ($n =~ /\A--/ and $x =~ /\A--/ and length($x) > 2) {
            return 1 if index($n, (split /=/, $x, -1)[0]) == 0 or index($x, $n . q{=}) == 0;
        }
    }
    return 0;
}
sub nb_ {
    my ($r, $w, $j) = @_;
    my ($q, @n) = @$r;
    my $p = bn_($w->[$j]);
    if (substr($q, -1) eq q{*}) {
        return 0 unless index($p, substr($q, 0, length($q) - 1)) == 0;
    } else {
        return 0 unless $p eq $q;
    }
    return 1 unless @n;
    my @a = @{$w}[$j + 1 .. $#$w];
    if ($p eq q{git}) {
        my $i = 0;
        $i += $GV{$a[$i]} ? 2 : 1 while $i < @a and $a[$i] =~ /\A-/;
        return 0 unless $i < @a and $a[$i] eq $n[0];
        splice(@a, 0, $i + 1);
        shift @n;
    }
    for my $n (@n) { return 0 unless ha_($n, @a); }
    return 1;
}
my %QV = map { $_ => 1 } qw(timeout flock chroot sg setarch);
sub rs_ {
    my ($w, $it) = @_;
    my $n = @$w;
    my @R = (0) x ($n + 1);
    my @P = ($n) x ($n + 1);
    my @C = (0) x ($n + 1);
    for my $i (reverse 0 .. $n - 1) {
        my $x = $w->[$i];
        $C[$i] = ($C[$i + 1] or $x =~ /\A-[A-Za-z0-9]*c/) ? 1 : 0;
        $P[$i] = ($KW{$x} or $x =~ $AS or (($x eq q{-p} or $x eq q{--}) and $i and $w->[$i - 1] eq q{time})) ? $P[$i + 1] : $i;
        my $k = $P[$i];
        next if $k == $n;
        my $p = bn_($w->[$k]);
        if ($p eq q{source} or $p eq q{.} or ($E{$p} and not $C[$k + 1]) or ($it and $IT{$p} and not grep { not ($_ eq q{-} or /\A-[^ceEmnpr]+\z/) } @{$w}[$k + 1 .. $n - 1])) {
            $R[$i] = 1;
            next;
        }
        next unless $Q{$p} or $E{$p};
        my ($v, $o) = ($QV{$p} ? 1 : 0, 0);
        for my $j ($k + 1 .. $n - 1) {
            my $y = $w->[$j];
            if ($y =~ /\A-/) { $o = 1; }
            elsif ($R[$j]) { $R[$i] = 1; last; }
            elsif ($y =~ /\A[A-Za-z_][A-Za-z0-9_]*=/) { last; }
            elsif ($o or $y =~ /\A[0-9]/) { $o = 0; }
            elsif ($v) { $v--; }
            else { last; }
        }
    }
    return $R[0];
}
my %KS = map { $_ => 1 } (chr(123), chr(125), chr(33), qw(if then else elif do while until coproc));
my $PC = q{[A-Za-z0-9_.+:,\x40-]};
my $PN = qr/\A\x22\x24(?:[A-Za-z_][A-Za-z0-9_]*|\x7b[A-Za-z_][A-Za-z0-9_]*\x7d)((?:\/$PC+)+)\x22\z/;
my $PP = qr/\A~?(?:$PC|\/)+\z/;
my %PT = (time => [q{pavq}, q{fo}, q{portability append verbose quiet}, q{format output}, 0, q{}], exec => [q{cl}, q{a}, q{}, q{}, 0, q{}], command => [q{p}, q{}, q{}, q{}, 0, q{vV}], builtin => [q{}, q{}, q{}, q{}, 0, q{}], nohup => [q{}, q{}, q{}, q{}, 0, q{}], env => [q{i0v}, q{uC}, q{ignore-environment null debug list-signal-handling block-signal default-signal ignore-signal}, q{unset chdir}, 0, q{}], xargs => [q{0rtpxo}, q{adEILnPs}, q{null no-run-if-empty verbose interactive exit open-tty show-limits eof replace max-lines}, q{arg-file delimiter max-args max-procs max-chars process-slot-var}, 0, q{}], sudo => [q{AbEHiKknPSsBN}, q{CDghpRrTtUu}, q{askpass background preserve-env set-home login remove-timestamp reset-timestamp non-interactive preserve-groups stdin shell bell no-update}, q{close-from chdir group host prompt chroot role command-timeout type other-user user}, 0, q{elVv}], doas => [q{Lns}, q{aCu}, q{}, q{}, 0, q{}], nice => [q{0123456789}, q{n}, q{}, q{adjustment}, 0, q{}], timeout => [q{v}, q{ks}, q{foreground preserve-status verbose}, q{kill-after signal}, 1, q{}], stdbuf => [q{}, q{ioe}, q{}, q{input output error}, 0, q{}], setsid => [q{cfw}, q{}, q{ctty fork wait}, q{}, 0, q{}]);
sub sb_ { my ($s, $a, $b) = @_; my $n = length $s; $b = $n if $b > $n; return $a >= $b ? q{} : substr($s, $a, $b - $a); }
sub me_ {
    my ($s, $i, $a) = @_;
    $a //= q{(};
    my $b = $a eq q{(} ? q{)} : chr(125);
    my ($d, $n) = (0, length $s);
    while ($i < $n) {
        my $x = substr($s, $i, 1);
        if ($x eq qq{\\}) { $i += 2; next; }
        if ($x eq qq{\x27}) { my $j = index($s, $x, $i + 1); $i = $j < 0 ? $n : $j + 1; next; }
        if ($x eq qq{\x22}) {
            $i++;
            $i += substr($s, $i, 1) eq qq{\\} ? 2 : 1 while $i < $n and substr($s, $i, 1) ne $x;
        } elsif ($x eq $a) {
            $d++;
        } elsif ($x eq $b) {
            $d--;
            return $i + 1 unless $d;
        }
        $i++;
    }
    return $n;
}
sub ar_ {
    my ($s, $i) = @_;
    my $j = me_($s, $i + 1);
    return -1 unless substr($s, $i, 3) eq qq{\x24((} and $j - 2 >= $i + 3 and substr($s, $j - 2, 2) eq q{))};
    my $d = 0;
    for my $x (split //, substr($s, $i + 3, $j - $i - 5)) {
        $d += ($x eq q{(} ? 1 : 0) - ($x eq q{)} ? 1 : 0);
        return -1 if $d < 0;
    }
    return $j;
}
sub ns_ {
    my ($s, $N) = @_;
    my ($i, $n) = (0, length $s);
    while ($i < $n) {
        my $x = substr($s, $i, 1);
        if ($x eq qq{\\}) {
            $i += 2;
        } elsif ($x eq q{`}) {
            my $j = $i + 1;
            $j += substr($s, $j, 1) eq qq{\\} ? 2 : 1 while $j < $n and substr($s, $j, 1) ne $x;
            push @$N, sb_($s, $i + 1, $j);
            $i = $j + 1;
        } elsif ($x eq qq{\x24} and $i + 1 < $n and substr($s, $i + 1, 1) eq q{(}) {
            my $j = ar_($s, $i);
            if ($j < 0) {
                $j = me_($s, $i + 1);
                push @$N, sb_($s, $j - 1, $j) eq q{)} ? sb_($s, $i + 2, $j - 1) : sb_($s, $i + 2, $j);
            } else {
                ns_(sb_($s, $i + 3, $j - 2), $N);
            }
            $i = $j;
        } else {
            $i++;
        }
    }
}
sub sx_ {
    my ($s) = @_;
    my (@C, @N, @H, @w);
    my $fl = 0;
    my ($t, $r, $h, $g, $p, $dp, $i, $n) = (q{}, q{}, 0, 0, 0, 0, 0, length $s);
    my $ew = sub {
        if ($h) {
            push @w, [$t, $r] unless $g;
            $g = 0;
        }
        ($t, $r, $h) = (q{}, q{}, 0);
    };
    my $ec = sub {
        $ew->();
        $g = 0;
        if (@w) {
            push @C, [[@w], $p, $_[0], $_[1], $dp, $fl];
            $fl = $dp;
        }
        @w = ();
        $p = 0;
    };
    my $ad = sub { $t .= $_[0]; $r .= $_[1]; $h = 1; };
    while ($i < $n) {
        my $x = substr($s, $i, 1);
        my $y = $i + 1 < $n ? substr($s, $i + 1, 1) : q{};
        if ($x eq qq{\x27}) {
            my $j = index($s, $x, $i + 1);
            $j = $n if $j < 0;
            $ad->(sb_($s, $i + 1, $j), sb_($s, $i, $j + 1));
            $i = $j + 1;
        } elsif ($x eq qq{\x22}) {
            my ($j, $u) = ($i + 1, q{});
            while ($j < $n and substr($s, $j, 1) ne $x) {
                my $c = substr($s, $j, 1);
                if ($c eq qq{\\} and $j + 1 < $n) {
                    my $e = substr($s, $j + 1, 1);
                    if (index(qq{\x24`\x22\\}, $e) >= 0) { $u .= $e; }
                    elsif ($e ne qq{\n}) { $u .= $c . $e; }
                    $j += 2;
                } elsif ($c eq qq{\x24} and $j + 1 < $n and substr($s, $j + 1, 1) eq q{(}) {
                    my $k = me_($s, $j + 1);
                    $u .= sb_($s, $j, $k);
                    $j = $k;
                } else {
                    $u .= $c;
                    $j++;
                }
            }
            ns_(sb_($s, $i + 1, $j), \@N);
            $ad->($u, sb_($s, $i, $j + 1));
            $i = $j + 1;
        } elsif ($x eq qq{\\}) {
            $ad->($y, $x . $y) unless $y eq qq{\n};
            $i += 2;
        } elsif ($x eq qq{\x24} and $y eq qq{\x27}) {
            my $j = $i + 2;
            $j += substr($s, $j, 1) eq qq{\\} ? 2 : 1 while $j < $n and substr($s, $j, 1) ne $y;
            $ad->(sb_($s, $i + 2, $j), sb_($s, $i, $j + 1));
            $i = $j + 1;
        } elsif ($x eq qq{\x24} and ($y eq q{(} or $y eq chr(123))) {
            my $j = me_($s, $i + 1, $y);
            ns_($y eq q{(} ? sb_($s, $i, $j) : sb_($s, $i + 2, $j), \@N);
            $ad->(sb_($s, $i, $j), sb_($s, $i, $j));
            $i = $j;
        } elsif ($x eq q{`}) {
            my $j = $i + 1;
            $j += substr($s, $j, 1) eq qq{\\} ? 2 : 1 while $j < $n and substr($s, $j, 1) ne $x;
            push @N, sb_($s, $i + 1, $j);
            $ad->(sb_($s, $i, $j + 1), sb_($s, $i, $j + 1));
            $i = $j + 1;
        } elsif (($x eq q{<} or $x eq q{>}) and $y eq q{(}) {
            my $j = me_($s, $i + 1);
            push @N, sb_($s, $j - 1, $j) eq q{)} ? sb_($s, $i + 2, $j - 1) : sb_($s, $i + 2, $j);
            $ad->(sb_($s, $i, $j), sb_($s, $i, $j));
            $i = $j;
        } elsif ($x eq q{<} or $x eq q{>} or ($x eq q{&} and $y eq q{>})) {
            $h = 0 if $h and $r =~ /\A(?:[0-9]+|\x7b[A-Za-z_][A-Za-z0-9_]*\x7d)\z/;
            $ew->();
            pos($s) = $i;
            $s =~ /\G(&>>?|<<<|<<-?|<>|<&|>>|>&|>\||[<>])/gc;
            my $m = $1;
            $i = pos($s);
            if ($m eq q{<<} or $m eq q{<<-}) {
                $s =~ /\G[ \t]*((?:[^\s;|&<>()\x27\x22\\]|\\.|\x27[^\x27]*\x27|\x22[^\x22]*\x22)*)/gc;
                my $k = $1;
                $i = pos($s);
                push @H, [dq_($k), $m eq q{<<-} ? 1 : 0, dq_($k) ne $k ? 1 : 0];
            } else {
                $g = 1;
            }
        } elsif ($x eq q{#} and not $h) {
            my $j = index($s, qq{\n}, $i);
            $i = $j < 0 ? $n : $j;
        } elsif ($x eq q{ } or $x eq qq{\t}) {
            $ew->();
            $i++;
        } elsif ($x eq qq{\n} or $x eq qq{\r} or $x eq q{;}) {
            $ec->(0, $x);
            $i++;
            if ($x eq qq{\n}) {
                for my $d (@H) {
                    my $b = $i;
                    while ($i < $n) {
                        my $j = index($s, qq{\n}, $i);
                        $j = $n if $j < 0;
                        my $l = sb_($s, $i, $j);
                        $i = $j + 1 < $n ? $j + 1 : $n;
                        $l =~ s/\A\t+// if $d->[1];
                        last if $l eq $d->[0];
                    }
                    ns_(sb_($s, $b, $i), \@N) unless $d->[2];
                }
                @H = ();
            }
        } elsif ($x eq q{&}) {
            $ec->(0, $y eq q{&} ? q{&&} : $x);
            $i += $y eq q{&} ? 2 : 1;
        } elsif ($x eq q{|}) {
            $ec->(0, $y eq q{|} ? q{} : $x);
            $p = $y eq q{|} ? 0 : 1;
            $i += ($y eq q{|} or $y eq q{&}) ? 2 : 1;
        } elsif ($x eq q{(}) {
            if ($h and substr($r, -1) eq q{=}) {
                my $j = me_($s, $i);
                ns_(sb_($s, $i, $j), \@N);
                $ad->(sb_($s, $i, $j), sb_($s, $i, $j));
                $i = $j;
            } else {
                $ec->(0, $x);
                $dp++;
                $i++;
            }
        } elsif ($x eq q{)}) {
            if ($dp) {
                $ec->(0, $x);
                $dp--;
                $fl = $dp if $dp < $fl;
            } else {
                $ec->(1, $x);
                my $k = $#C;
                while ($k >= 0 and ($C[$k][2] or $C[$k][3] eq q{|})) {
                    $C[$k][2] = 1;
                    $k--;
                }
            }
            $i++;
        } else {
            $ad->($x, $x);
            $i++;
        }
    }
    $ec->(0, q{});
    return (\@C, \@N);
}
sub pw_ {
    my ($r) = @_;
    return $r if $r eq q{[} or $r eq q{[[} or $r eq qq{\x24};
    return $1 if $r =~ $PN;
    $r =~ s/\x27((?:$PC|\/)*)\x27|\x22((?:$PC|\/)*)\x22/defined $1 ? $1 : $2/ge;
    return $r =~ $PP ? $r : undef;
}
sub po_ {
    my ($W, $i, $p) = @_;
    my ($f, $v, $lf, $lv, $k, $z) = @{$PT{$p}};
    my @lf = split q{ }, $lf;
    my @lv = split q{ }, $lv;
    my ($n, $j) = (scalar(@$W), $i + 1);
    while ($j < $n) {
        my $x = $W->[$j][0];
        if ($x eq q{--}) { $j++; last; }
        if ($p eq q{env} and $x eq q{-}) { $j++; next; }
        if (substr($x, 0, 2) eq q{--}) {
            my $e = index($x, q{=});
            my $a = $e < 0 ? substr($x, 2) : substr($x, 2, $e - 2);
            return [join q{ }, ($e < 0 ? () : (substr($x, $e + 1))), map { $_->[0] } @{$W}[$j + 1 .. $n - 1]] if $p eq q{env} and index(q{split-string}, $a) == 0;
            my @m = grep { $_ eq $a } @lf, @lv;
            @m = grep { index($_, $a) == 0 } @lf, @lv unless @m;
            return -2 unless @m == 1;
            $j += ($e >= 0 or grep { $_ eq $m[0] } @lf) ? 1 : 2;
        } elsif (length($x) > 1 and substr($x, 0, 1) eq q{-}) {
            my $g = 1;
            for my $c (1 .. length($x) - 1) {
                my $y = substr($x, $c, 1);
                last if $p eq q{xargs} and index(q{eil}, $y) >= 0;
                return -1 if index($z, $y) >= 0;
                if ($p eq q{env} and $y eq q{S}) {
                    my $o = substr($x, $c + 1);
                    return [join q{ }, (length $o ? ($o) : ()), map { $_->[0] } @{$W}[$j + 1 .. $n - 1]];
                }
                if (index($v, $y) >= 0) {
                    $g = length(substr($x, $c + 1)) ? 1 : 2;
                    last;
                }
                return -2 unless index($f, $y) >= 0;
            }
            $j += $g;
        } else {
            last;
        }
    }
    $j++ while ($p eq q{env} or $p eq q{sudo}) and $j < $n and $W->[$j][0] =~ $AS;
    $j += $k;
    return $j < $n ? $j : -1;
}
sub wk_ {
    my ($W, $i, $X) = @_;
    my $n = @$W;
    while ($i < $n) {
        if (++$X->{s} > 64) { $X->{u} = 1; return; }
        $i++ while $i < $n and ($KS{$W->[$i][1]} or $W->[$i][1] =~ $AS);
        return if $i >= $n;
        my $p = pw_($W->[$i][1]);
        unless (defined $p) { $X->{u} = 1; return; }
        $p = bn_($p);
        push @{$X->{p}}, $i;
        my @a = map { $_->[0] } @{$W}[$i + 1 .. $n - 1];
        if ($PT{$p}) {
            my $j = po_($W, $i, $p);
            if (ref $j) { push @{$X->{n}}, $j->[0]; return; }
            if ($j < 0) { $X->{u} = 1 if $j == -2; return; }
            $i = $j;
        } elsif (($p eq q{busybox} or $p eq q{toybox}) and @a and substr($a[0], 0, 1) ne q{-}) {
            $i++;
        } elsif ($p eq q{eval}) {
            push @{$X->{n}}, join(q{ }, @a);
            return;
        } elsif ($E{$p} or $p eq q{su}) {
            my ($c, $j) = (0, 0);
            while ($j < @a) {
                my $x = $a[$j++];
                if ($c and $x =~ /\A[-+][oO]\z/) { $j++; }
                elsif ($c and not $x =~ /\A[-+]./s) { push @{$X->{n}}, $x; return; }
                elsif ($x =~ /\A-[A-Za-z]*c[A-Za-z]*\z/ or ($p eq q{su} and $x eq q{--command})) { $c = 1; }
                elsif ($p eq q{su} and substr($x, 0, 10) eq q{--command=}) { push @{$X->{n}}, substr($x, 10); return; }
            }
            return;
        } elsif ($p eq q{find}) {
            for my $j (0 .. $#a - 1) { wk_($W, $i + $j + 2, $X) if $a[$j] =~ /\A-(?:exec|execdir|ok|okdir)\z/; }
            return;
        } elsif ($Q{$p} and not $S{$p} and $p ne q{slogin}) {
            my ($k, $o) = ($QV{$p} ? 1 : 0, 0);
            for my $j ($i + 1 .. $n - 1) {
                my $x = $W->[$j][0];
                if (substr($x, 0, 1) eq q{-}) { $o = 1; }
                elsif ($o or $x =~ /\A(?:[0-9]|\z)/) { $o = 0; wk_($W, $j, $X); }
                elsif ($k) { $k--; }
                else { wk_($W, $j, $X); last; }
            }
            return;
        } else {
            return;
        }
    }
}
my %WD = (du => [q{dtBX}, q{}, 0], tree => [q{LIPHTo}, q{}, 0], ls => [q{IwT}, q{}, 0], grep => [q{efmABCdD}, q{ef}, 1], rg => [q{efgtTmABCjMrdE}, q{ef}, 1], ag => [q{ABCmGgp}, q{g}, 1], ack => [q{ABCmg}, q{fg}, 1], fd => [q{eEtdcjS}, q{}, 1]);
my %WN = (dir => q{ls}, vdir => q{ls}, egrep => q{grep}, fgrep => q{grep}, zgrep => q{grep}, rgrep => q{grep}, fdfind => q{fd});
my %WL = map { $_ => 1 } qw(--type --type-not --glob --iglob --max-depth --context --after-context --before-context --max-count --include --exclude --exclude-dir --ignore --threads --extension --sort --replace --encoding --regexp --file);
sub op_ {
    my ($p, @a) = @_;
    my ($n, $i) = (scalar(@a), 0);
    if ($p eq q{find}) {
        while ($i < $n and $a[$i] =~ /\A-(?:[HLPD]|O[0-9]*)\z/) { $i += $a[$i] eq q{-D} ? 2 : 1; }
        my $j = $i;
        $j++ while $j < $n and not $a[$j] =~ /\A[-()\x21]/;
        return ([$i .. $j - 1], $j <= $i ? 1 : 0);
    }
    my @P = grep { not $a[$_] =~ /\A-/ } 0 .. $n - 1;
    my @N = grep { not $a[$_] =~ /\A--exclude/ and not ($_ and $a[$_ - 1] =~ /\A--exclude(?:-dir)?\z/) } 0 .. $n - 1;
    $p = $WN{$p} // $p;
    return ([grep { @P < 2 or not $_ == $n - 1 or not $_ == $P[-1] } @N], 0) if $p eq q{mv} or $p eq q{ln};
    return ([@N], 0) unless $WD{$p};
    my ($v, $q, $k) = @{$WD{$p}};
    @P = ();
    my @G;
    my $l = 1;
    while ($i < $n) {
        my $x = $a[$i++];
        if ($x eq q{--}) { push @P, $i .. $n - 1; last; }
        last if $p eq q{fd} and $x =~ /\A(?:-x|-X|--exec|--exec-batch)\z/;
        if ($x =~ /\A--/) {
            my ($b) = $x =~ /\A([^=]*)/;
            my $g = $b =~ /\A--(?:reg(?:e|ex|exp)?|files?)\z/ ? 1 : 0;
            my $f = $b =~ /\A--(?:search-path|base-directory)\z/ ? 1 : 0;
            $k = 0 if $g;
            if ($f) { $l = 0; push @G, $x eq $b ? $i : $i - 1; }
            elsif (not $g and not $WL{$b} and not $b =~ /\A--exclude/ and $x ne $b) { push @G, $i - 1; }
            $i++ if $WL{$x} or ($x eq $b and ($f or ($g and $x ne q{--files})));
        } elsif ($x =~ /\A-./s) {
            for my $j (1 .. length($x) - 1) {
                my $y = substr($x, $j, 1);
                $k = 0 if index($q, $y) >= 0;
                next if index($v, $y) < 0;
                $i++ if $j + 1 == length $x;
                last;
            }
        } else {
            push @P, $i - 1;
        }
    }
    return ([grep { $_ < $n } @G, @P[$k .. $#P]], ($l and @P <= $k) ? 1 : 0);
}
sub al_ { my ($t) = @_; $t =~ s{(\A|/)[\]\[*?.\x21^]*[*][\]\[*?.\x21^]*\z}{$1.}; return $t; }
sub gt_ {
    my ($x, $D, $a) = @_;
    $x =~ s/\x24\(pwd\)|`pwd`/\x24PWD/g;
    my @r;
    for my $t (@{br_(eg_(th_($x))) || []}) {
        $t = al_($t) if $a;
        my $q = rp_($t);
        push @r, defined $q ? (map { $_ . q{/} . $q } @$D) : ($t);
    }
    return map { nz_($_) } @r;
}
sub hr_ {
    my ($w, $D, $a) = @_;
    my ($x, $r) = @$w;
    return 0 if $x =~ /\A~/ and not $r =~ /\A~/;
    my @p = split /=/, $x, -1;
    for my $t (gt_($x, $D, $a), gt_($p[-1] // q{}, $D, $a)) { return 1 if ho_($t); }
    return 0;
}
sub dj_ {
    my %s;
    my @r = grep { not $s{$_}++ } @_;
    return @r if @r <= 8;
    return ((grep { ho_($_) } @r), (grep { not ho_($_) } @r))[0 .. 7];
}
sub od_ {
    my ($T, $D) = @_;
    my @r;
    for my $i (0 .. $#$T) {
        my ($x, $y) = ($T->[$i], q{});
        if (($x eq q{-C} or $DO{$x}) and $i < $#$T) { $y = $T->[$i + 1]; }
        elsif ($x =~ /\A-C(.*)\z/s) { $y = $1; }
        elsif ($x =~ /\A([^=]*)=(.*)\z/s and $DO{$1}) { $y = $2; }
        push @r, gt_($y, $D) if length $y and not $y =~ /\A(?:-|[0-9]+\z)/;
    }
    return @r ? [dj_(@r)] : $D;
}
sub wt_ {
    my ($w, $P, $D, $pi) = @_;
    my @T = map { $_->[0] } @$w;
    my $E = od_(\@T, $D);
    my $m = 0;
    for my $j (@$P) {
        my $p = bn_($T[$j]);
        my @a = @T[$j + 1 .. $#T];
        my %f;
        fs_($_, \%f) for @a;
        if ($p eq q{rm} or rq_($p, \%f)) {
            my ($I, $k) = op_($p, @a);
            for my $i (@$I) { return 1 if hr_($w->[$j + 1 + $i], $E, $p eq q{rm}); }
            return 1 if $k and not $m and not ($pi and $p =~ /\A(?:rg|ag|ack)\z/) and grep { ho_($_) } @$E;
        }
        $m = 1 if $p eq q{xargs} or $p eq q{parallel};
    }
    return 0;
}
sub cg_ {
    my ($T, $P, $D, $S) = @_;
    my $p = @$P ? bn_($T->[$P->[-1]]) : q{};
    return @$S if $p eq q{popd};
    return () unless $p =~ /\A(?:cd|pushd|chdir)\z/;
    for my $x (@{$T}[$P->[-1] + 1 .. $#$T]) {
        return @$S if $x eq q{-} or $x =~ /\A\+/;
        return gt_($x, $D) unless $x =~ /\A-/;
    }
    return $p eq q{pushd} ? @$S : (q{~});
}
sub sj_ {
    my ($s, $X, $d, $D) = @_;
    if ($d > 6) { $X->{u} = 1; return; }
    my ($C, $M) = sx_($s);
    my $S = $D;
    my @G = ([0, $D]);
    my @L;
    for my $c (@$C) {
        pop @G while $G[-1][0] > $c->[5];
        next if $c->[2];
        $D = $G[-1][1];
        push @G, [$c->[4], $D] if $c->[4] > $G[-1][0];
        my %Y = (s => 0, u => 0, p => [], n => []);
        wk_($c->[0], 0, \%Y);
        $X->{u} = 1 if $Y{u};
        my @T = map { $_->[0] } @{$c->[0]};
        $X->{h} = 1 if not $X->{h} and wt_($c->[0], $Y{p}, $D, $c->[1]);
        push @L, map { [$_, od_(\@T, $D)] } @{$Y{n}};
        my @t = ($c->[1] or $c->[3] eq q{|} or $c->[3] eq q{&}) ? () : cg_(\@T, $Y{p}, $D, $S);
        if (@t) {
            $G[-1] = [$c->[4], [$c->[3] eq q{&&} ? dj_(@t) : dj_(@$D, @t)]];
            $S = [dj_(@$S, @t)];
        }
        next unless $B;
        for my $r (@$B) {
            for my $j (@{$Y{p}}) { $X->{b} = 1 if nb_($r, \@T, $j); }
        }
    }
    @L = ((map { [$_, $S] } @$M), @L);
    $X->{c} += @L + @$C;
    if ($X->{c} > 4096) { $X->{u} = 1; return; }
    sj_($_->[0], $X, $d + 1, $_->[1]) for @L;
}
my $RX = join q{}, q{(?:(?<}, chr(33), q{[^\s;|&()])[0-9]+)?(?<}, chr(33), q{[<>])(?:&>>?|>>?[&|]?|<>?&?)(?}, chr(33), q{[<>(])[ \t]*[^\s;|&<>()`\x24\x7b\x7d\x21]*};
$RX = qr/$RX/;
sub lb_ {
    my ($v) = @_;
    my %f;
    for my $u ($v, jn_($v)) { $f{$_} = 1 for $u, dc_($u), nv_($u), nv_(dc_($u)); }
    for my $z (keys %f) {
        next unless index($z, chr(123)) >= 0;
        $z =~ tr/,/ /;
        $f{$z} = 1;
    }
    my $m = grep { $_->[0] eq qq{\x40pipe_to_shell} } @$B;
    for my $s (map { dq_($_) } keys %f) {
        my $h = ($m and (index($s, q{<(}) >= 0 or index($s, q{<<}) >= 0));
        $s =~ s/\|\|/;/g;
        $s =~ s/$RX/ /g;
        $s =~ s/(\|&?)(?:\s*[(\x7b])+/$1/g;
        while ($s =~ /(\|&?)?([^;|&<>()`\x24\x7b\x7d\x21\n\r]+)/g) {
            my ($k, $t) = ($1, $2);
            my @w = split q{ }, $t;
            next unless @w;
            return 1 if $m and (($k and rs_(\@w, 1)) or ($h and rs_(\@w)));
            my @j = ps_(\@w);
            for my $r (@$B) {
                for my $j (@j) { return 1 if nb_($r, \@w, $j); }
            }
        }
    }
    return 0;
}
sub off_ {
    my ($n) = @_;
    return q{deny} if defined $J and dp_($J);
    my %r;
    for my $v (values %$c) { $r{vd_($v, $n eq q{Bash})} = 1; }
    $r{fr_($n) // q{}} = 1;
    $r{hook_files} = 1 if $n =~ /\A(?:Edit|Write|MultiEdit|NotebookEdit)\z/ and grep { hw_($_) == 2 } (values %$c, values %$ch);
    my %X = (u => 0, b => 0, h => 0, c => 0);
    sj_($c->{command} // q{}, \%X, 0, [defined $J ? nz_($J) : ()]) if $n eq q{Bash};
    $r{own_directory} = 1 if $X{h};
    return $r{deny} ? q{deny} : q{bar} if $B and $n eq q{Bash} and ($X{b} or lb_($c->{command} // q{}));
    return q{program_unreadable} if $X{u} and $B and not $r{deny};
    for my $k (@RK) { return $k if $r{$k}; }
    return q{program_unreadable} if $X{u} and not $A;
    return q{variables} if $n eq q{Bash} and ($c->{command} // q{}) =~ /[\$`]/;
    return undef;
}
my $p = $ENV{MIMIR_HOOK_SOCKET} // q{};
my $D = $ARGV[1] // q{};
sub hs_ {
    return 0 unless length $D and -d $D;
    opendir(my $h, $D) or return 1;
    for my $n (readdir $h) {
        next unless $n =~ /\Ahook-.*\.sock\z/s;
        my $k = IO::Socket::UNIX->new(Peer => qq{$D/$n}, Timeout => 1);
        if ($k) { close $k; return 1; }
        my $r = 0 + $^E;
        return 1 unless $r == ENOENT or $r == ECONNREFUSED;
    }
    return 0;
}
my %F = (Bash => [q{command}], Read => [q{file_path}], Edit => [q{file_path}], Write => [q{file_path}], MultiEdit => [q{file_path}], NotebookEdit => [q{notebook_path}], Glob => [q{pattern}, q{path}], Grep => [q{path}, q{glob}]);
eval {
    binmode STDIN;
    my $in = q{};
    while (length($in) <= 8388608) {
        my $n = read(STDIN, $in, 65536, length $in);
        last unless $n;
    }
    say_(q{ask}, q{too_long}) if length($in) > 8388608;
    my $e = JSON::PP->new->utf8->allow_nonref->decode($in);
    say_(q{ask}, q{check_failed}) unless ref($e) eq q{HASH};
    my $t = $e->{tool_name};
    say_(q{ask}, q{check_failed}) unless defined $t and not ref $t;
    out_(q{none}) unless exists $F{$t};
    my $i = $e->{tool_input};
    say_(q{ask}, q{check_failed}) unless ref($i) eq q{HASH};
    my %c;
    for my $k (@{$F{$t}}) {
        my $v = $i->{$k};
        $c{$k} = $v if defined $v and not ref $v;
    }
    $c = \%c;
    $HL = [1, {tool_name => $t, tool_input => $c}];
    $EV = $e;
    say_(q{ask}, q{unreadable}) if $t eq q{Bash} and not exists $c{command};
    my $tl = 0;
    for my $v (values %c) {
        $o = q{deny} if lt_($v) or lt_(jn_($v));
        my $z = $v;
        utf8::encode($z);
        $tl = 1 if length($z) > 16384;
    }
    $o = q{deny} if $tl and grep { zo_($_) } values %c;
    if ($o ne q{deny} and pipe(my $hr, my $hw)) {
        my $k = fork();
        if (defined $k and not $k) {
            eval {
                my $h = (getpwuid($<))[7];
                my $r = defined $h ? eval { require Cwd; Cwd::realpath($h) } : undef;
                syswrite($hw, join(qq{\0}, grep { defined } $h, $r));
            };
            kill 9, $$;
            sleep 9 while 1;
        }
        close $hw;
        if (defined $k) {
            my ($v, $d) = (q{}, q{});
            vec($v, fileno($hr), 1) = 1;
            sysread($hr, $d, 16384) if select($v, undef, undef, 0.3) > 0;
            kill 9, $k;
            waitpid($k, 0);
            for my $y (split /\0/, $d) {
                utf8::decode($y);
                push @HM, $y if pk_($y) and length($y) > 1 and not grep { $_ eq $y } @HM;
            }
        }
        close $hr;
    }
    $ch = { map { $_ => th_($c{$_}) } keys %c };
    my $jw = $e->{cwd};
    my $jb = (defined $jw and not pk_($jw)) ? 1 : 0;
    $jw = undef if $jb;
    $J = th_($jw) if defined $jw;
    $o = (not $tl) ? off_($t) : (defined $J and dp_($J)) ? q{deny} : q{too_long} unless $o eq q{deny};
    fail_(q{unreadable}) if $jb;
    unless (length $p) {
        fail_(q{mimir_unreachable}) if hs_();
        away_(q{mimir_unreachable});
    }
    my $ak = sub {
        my $s = IO::Socket::UNIX->new(Peer => $p, Timeout => 2);
        unless ($s) {
            my $r = 0 + $^E;
            away_(q{mimir_unreachable}) if $r == ENOENT or $r == ECONNREFUSED;
            fail_(q{mimir_unreachable});
        }
        print {$s} $_[0];
        shutdown($s, 1);
        my $x = <$s>;
        close $s;
        return $x;
    };
    my $m = $ENV{MIMIR_PANE_MARK} // q{};
    my %k = (tool_name => $t, tool_input => \%c);
    my $l = JSON::PP->new->ascii->canonical->encode({v => 1, mark => $m, check => \%k}) . qq{\n};
    fail_(q{too_long}) if length($l) > 65537;
    my %n = %k;
    $n{cwd} = $jw if defined $jw;
    $n{home} = [@HM] if @HM;
    my @q = keys(%n) > 2 ? ([2, \%n]) : ();
    my $g = $e->{permission_mode};
    if (defined $g and not ref $g and $g =~ /\A[A-Za-z]/) {
        my %g = (%n, permission_mode => (grep { $_ eq $g } qw(default plan acceptEdits auto dontAsk bypassPermissions)) ? $g : q{other});
        unshift @q, [3, \%g];
    }
    $HL = $q[0] if @q;
    my ($x, $w);
    for my $q (@q) {
        my $z = JSON::PP->new->ascii->canonical->encode({v => $q->[0], mark => $m, check => $q->[1]}) . qq{\n};
        next if length($z) > 65537;
        $x = $ak->($z);
        $w = 1 unless defined $x and ($x eq qq{ask unreadable\n} or $x eq qq{ask newer\n});
        last if $w;
    }
    $x = $ak->($l) unless $w;
    say_(q{deny}, q{ssh_files}) if ($o // q{}) eq q{deny};
    say_(q{deny}, q{bar}) if ($o // q{}) eq q{bar};
    say_(q{deny}, $o) if $B and ($o // q{}) =~ /\A(?:program_unreadable|too_long)\z/;
    fail_(q{mimir_unreadable}) unless defined $x and length $x;
    if ($x eq qq{none\n}) {
        out_(q{none}) if ($o // q{variables}) eq q{variables} or ($B and $A and $o eq q{undecided});
        fail_(q{undecided});
    }
    say_(q{ask}, q{mimir_unreadable}) unless $x =~ /\A(deny|ask) ([a-z_]{1,32})\n\z/;
    say_($1, $2);
    1;
} or fail_(q{check_failed});
