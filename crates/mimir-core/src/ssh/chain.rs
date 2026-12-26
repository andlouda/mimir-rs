//! The way to a host through its jump hosts (`docs/SPEC.md`, "Ketten von
//! Jump Hosts").
//!
//! Every hop has an `ssh` of its own, which hands the bytes on to the next
//! one (`-W`). The `ssh` of the login has the one to the last hop as its
//! `ProxyCommand`, that one has the one to the hop before it as its own, and
//! so on back to the first hop, the only one this machine connects to:
//!
//! ```text
//! ssh target  ← ProxyCommand: ssh -W target hop3
//!                             ← ProxyCommand: ssh -W hop3 hop2
//!                                             ← ProxyCommand: ssh -W hop2 hop1
//! ```
//!
//! Not `ProxyJump`: with it a hop would get neither Mimir's file of known
//! hosts nor a login of its own. So:
//!
//! - **Every hop is checked like a direct connection**: its `ssh` reads the
//!   same files of known hosts, and a key that changed ends it, and with it
//!   the whole way. Nothing of what comes after it has started a login then.
//! - **No hop gets an agent that is not the user's own, and nothing is
//!   forwarded** ([`jump_agent`]).
//! - **Every word is quoted for every level** ([`nested_word`]), and a value
//!   that cannot be carried safely is refused before anything starts.
//! - **Only the login goes the way.** The line is known to
//!   [`SshHost::making`] alone; what rides on the shared connection never
//!   sees it.

use super::*;
use crate::askpass::Hop;
use crate::other_keys::offered_keys;
use crate::ssh_keys::{config_forwards_agent, config_offers_other_keys, STAND_IN_KEY};
use mimir_proto::ssh::{HopAt, SshJump, MAX_JUMPS};
use mimir_proto::SecretSlot;

/// The longest line of a way: one argument of a process has at most 128 KiB
/// on Linux, and the quotes of a line grow with every level.
const MAX_WAY: usize = 96 << 10;

/// What stands behind every line of a way: what the `ssh` to a hop says goes
/// to the terminal of the login. Without it nobody would hear it: an `ssh`
/// that is to stay in the background as the shared connection
/// (`ControlPersist`) starts its `ProxyCommand` with its error output on
/// `/dev/null` (seen with OpenSSH 9.2), and "the key of this hop changed"
/// became "connection closed". The login always has a terminal of its own.
const SAYS_IN_THE_PANE: &str = " 2>/dev/tty";

/// The shell every line of a way is written for and run by
/// ([`Chain::environment`]).
pub(super) const WAY_SHELL: &str = "/bin/sh";

/// The ways a host is made with: checked, and the same for every login that
/// adds nothing of its own ([`HopLogin`]).
#[derive(Debug, Clone, Default)]
pub(super) struct Chain {
    /// For each hop the program that carries the connection to it, `None`
    /// for the first, which this machine reaches itself.
    ways: Vec<Option<String>>,
    /// The program that carries the connection to the target; `None`
    /// without a jump host.
    line: Option<String>,
}

/// What one login gives the `ssh` to a hop beside what the profile says.
#[derive(Debug, Clone, Default)]
pub(super) struct HopLogin {
    /// A configuration of its own (`crate::other_keys`).
    config: Option<PathBuf>,
    /// What hands over the host key it is sent (`crate::handed_key`).
    known_hosts_command: Option<String>,
}

impl HopLogin {
    pub(super) fn new(config: Option<&PrivateConfig>, known_hosts_command: Option<&str>) -> Self {
        Self {
            config: config.map(|config| config.path().to_owned()),
            known_hosts_command: known_hosts_command.map(str::to_owned),
        }
    }
}

impl Chain {
    /// The ways of a profile. Refused: more hops than a profile may have, a
    /// way that comes by one place twice, and a value `ssh` or a shell
    /// could read as something else.
    pub(super) fn new(profile: &SshProfile, client: &SshClient) -> Result<Self, HostError> {
        if profile.jumps.len() > MAX_JUMPS {
            return Err(invalid(format!(
                "the profile has more than {MAX_JUMPS} jump hosts"
            )));
        }
        if !crate::ssh_profile::places_twice(profile).is_empty() {
            return Err(invalid(
                "the way through the jump hosts comes by one of them twice",
            ));
        }
        let logins = vec![HopLogin::default(); profile.jumps.len()];
        let mut ways = way_lines(profile, client, &logins)?;
        let line = ways.pop().flatten();
        Ok(Self { ways, line })
    }

    /// The program that carries the connection to the target.
    pub(super) fn line(&self) -> Option<&str> {
        self.line.as_deref()
    }

    /// What the `ssh` of a login through jump hosts gets in its environment,
    /// and with it every `ssh` of the way: the shell `ssh` hands its
    /// `ProxyCommand` to. `ssh` takes `$SHELL` for that, the user's own.
    /// The lines of the way are quoted for a shell that joins quoted pieces
    /// that stand side by side ([`nested_word`]), and the places of the
    /// `ssh` in the row of processes count on a shell that becomes what it
    /// starts (`exec`); `/bin/sh` does both, some login shells do neither
    /// (review of the patch for chains, S3). Nothing without a jump host:
    /// then no line of Mimir's is run, and a `ProxyCommand` of the user's
    /// own settings runs in the user's own shell as before.
    pub(super) fn environment(&self) -> Option<(&'static str, OsString)> {
        self.line
            .as_ref()
            .map(|_| ("SHELL", OsString::from(WAY_SHELL)))
    }
}

/// The program for each part of the way: `[None, to hop 2, …, to the
/// target]`, one more than there are hops.
fn way_lines(
    profile: &SshProfile,
    client: &SshClient,
    logins: &[HopLogin],
) -> Result<Vec<Option<String>>, HostError> {
    let mut ways = vec![None];
    for (jump, login) in profile.jumps.iter().zip(logins) {
        let way = ways.last().and_then(Option::as_deref);
        let words = jump_words_with(profile, jump, client, users_agent(), login, true, way)?;
        ways.push(Some(line_of(&words, &jump.host)?));
    }
    Ok(ways)
}

/// The line a shell is given for one hop: the `ssh` to it, which hands the
/// bytes on to whatever the `ssh` that runs the line wants to reach (`-W`).
///
/// `ssh` replaces `%` tokens in this line and then hands it to the user's
/// shell, whichever that is: every word is quoted for both.
fn line_of(words: &[String], host: &str) -> Result<String, HostError> {
    let mut line = String::new();
    for word in words {
        // What Mimir made itself holds quotes of its own.
        let made_here = ["ProxyCommand=", "KnownHostsCommand="]
            .iter()
            .any(|name| word.starts_with(name));
        line.push_str(&if made_here {
            nested_word(word)?
        } else {
            proxy_word(word)?
        });
        line.push(' ');
    }
    // The next host, as `ssh` fills it in: the only tokens of the line.
    line.push_str("'-W' '[%h]:%p' '--' ");
    line.push_str(&proxy_word(host)?);
    line.push_str(SAYS_IN_THE_PANE);
    if line.len() > MAX_WAY {
        return Err(invalid("the way through the jump hosts is too long"));
    }
    Ok(line)
}

/// The socket of the user's own SSH agent, as `SSH_AUTH_SOCK` named it when
/// Mimir first asked (at the first host it made): never one of Mimir's own
/// agents, which only ever go to an `ssh` as `-o IdentityAgent=`.
fn users_agent() -> Option<&'static Path> {
    static AGENT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    AGENT
        .get_or_init(|| std::env::var_os("SSH_AUTH_SOCK").map(PathBuf::from))
        .as_deref()
}

/// The agent the `ssh` to a jump host may ask, as its `IdentityAgent`: the
/// user's own (`users_agent`) where the client may use an agent and its
/// path is one `ssh` takes as it is, `none` otherwise.
///
/// Always named (`docs/SPEC.md`, "Jump Host und Agenten", finding V4): the
/// `ssh` to the jump host is started by the `ssh` of the login as its
/// `ProxyCommand`, with that one's environment, and `ssh` puts the value of
/// its own `IdentityAgent` into `SSH_AUTH_SOCK` before it starts it. For a
/// login with a key of Mimir's that is Mimir's agent for this login, and
/// the `ssh` to the jump host descends from the `ssh` of the login, so the
/// agent would answer it: the jump host would get the key and signatures
/// that are the target's alone.
fn jump_agent(client: &SshClient, users: Option<&Path>) -> String {
    match users {
        Some(path) if client.agent && crate::ssh_keys::is_safe_for_ssh(path) => {
            path.to_str().unwrap_or("none").to_owned()
        }
        _ => "none".to_owned(),
    }
}

/// The words of the `ssh` to one hop before what it is to do: the program,
/// then its options. It is started like the one to the target: with Mimir's
/// files, with the login the profile names for the hop, and with nothing of
/// an agent where the agent is off. It asks its own questions in the
/// terminal, and it checks the host key of the hop by itself.
///
/// `users` is the user's own agent, `way` the program that carries the
/// connection to this hop, and without `key_file` the key file of the hop is
/// left out, for `ssh -G` to say which keys the user's settings add.
/// [`line_of`] makes its line of these words, and `ssh -G` is asked with
/// them what `ssh` will make of the hop.
pub(super) fn jump_words_with(
    profile: &SshProfile,
    jump: &SshJump,
    client: &SshClient,
    users: Option<&Path>,
    login: &HopLogin,
    key_file: bool,
    way: Option<&str>,
) -> Result<Vec<String>, HostError> {
    check_word("jump host", &jump.host, 253, host_byte)?;
    // Without a user of its own the jump host is asked as the target's.
    let user = jump.way_hop(&profile.user).user;
    check_word("user of the jump host", &user, 128, user_byte)?;
    if jump.port == 0 {
        return Err(invalid("the port of the jump host is zero"));
    }
    let program = client
        .program
        .to_str()
        .ok_or_else(|| invalid("the name of ssh is not text"))?;
    let mut words = vec![program.to_owned()];
    if let Some(config) = login.config.as_ref().or(client.config.as_ref()) {
        words.extend(["-F".to_owned(), option_path(config)?]);
    }
    let mut set = |name: &str, value: &str| {
        words.extend(["-o".to_owned(), format!("{name}={value}")]);
    };
    // The way to the jump host is this program's alone: it shares none
    // and offers none.
    set("ControlMaster", "no");
    set("ControlPath", "none");
    set("ConnectTimeout", CONNECT_TIMEOUT);
    set("ServerAliveInterval", ALIVE_INTERVAL);
    set("ServerAliveCountMax", ALIVE_COUNT);
    if let Some(known_hosts) = &client.known_hosts {
        set("UserKnownHostsFile", &option_path(known_hosts)?);
    }
    if let Some(global) = client.global_known_hosts()? {
        set("GlobalKnownHostsFile", &global);
    }
    // Never the agent of the login it is started by, and nothing is
    // forwarded to the jump host ([`jump_agent`]).
    set("IdentityAgent", &jump_agent(client, users));
    set("ForwardAgent", "no");
    match jump.auth {
        SshAuth::Key => {
            let path = &jump.key_path;
            // `ssh` reads `%` in the path of a key as a token of its own,
            // on top of the one it reads in this line.
            if path.is_empty() || path.len() > 1024 || path.starts_with('-') || path.contains('%') {
                return Err(invalid(
                    "the path of the jump host's key is empty or not a path",
                ));
            }
            set("IdentitiesOnly", "yes");
            if key_file {
                words.extend(["-i".to_owned(), path.clone()]);
            }
        }
        SshAuth::Password => {
            set("PreferredAuthentications", "password,keyboard-interactive");
            set("PubkeyAuthentication", "no");
        }
        SshAuth::Agent => {}
    }
    words.extend([
        "-p".to_owned(),
        jump.port.to_string(),
        "-l".to_owned(),
        user,
    ]);
    let made_here = [
        ("KnownHostsCommand", login.known_hosts_command.as_deref()),
        ("ProxyCommand", way),
    ];
    for (name, value) in made_here {
        if let Some(value) = value {
            words.extend(["-o".to_owned(), format!("{name}={value}")]);
        }
    }
    Ok(words)
}

/// Whether some shell reads this word as something else even inside single
/// quotes: a control character, an exclamation mark, and a backslash where
/// it could take the next character or the closing quote with it.
fn read_in_quotes(word: &str) -> bool {
    word.is_empty()
        || word
            .chars()
            .any(|character| character.is_control() || character == '!')
        || word.contains("\\\\")
        || word.contains("\\'")
        || word.ends_with('\\')
}

fn unsafe_word() -> HostError {
    invalid(
        "a value for the jump host has a quote, an exclamation mark, a control \
         character or a backslash that a shell could read as something else",
    )
}

/// A word of the program for a jump host. It stands in single quotes, and a
/// `%` is doubled so that `ssh` leaves it alone. A word with a character
/// that some shell reads even inside single quotes is refused, and so is a
/// quote.
pub(super) fn proxy_word(word: &str) -> Result<String, HostError> {
    if read_in_quotes(word) || word.contains('\'') {
        return Err(unsafe_word());
    }
    Ok(format!("'{}'", word.replace('%', "%%")))
}

/// The same for a word that holds quotes because Mimir made it of quoted
/// words: a whole line for the next level. A quote is written as `'"'"'`
/// and not with a backslash: a fish reads a backslash also inside single
/// quotes, and the lines of a chain stand inside each other. Only a line
/// whose every value passed [`proxy_word`] comes here.
fn nested_word(word: &str) -> Result<String, HostError> {
    if read_in_quotes(word) {
        return Err(unsafe_word());
    }
    let word = word.replace('%', "%%").replace('\'', "'\"'\"'");
    Ok(format!("'{word}'"))
}

/// Who may get a stored secret at a login ([`SshHost::login_hops`]), and
/// why a secret was withheld from a hop, if one was.
#[derive(Debug, Default)]
pub(crate) struct LoginHops {
    pub(crate) hops: Vec<Hop>,
    /// The first hop whose secret was withheld because its host key is not
    /// really checked, as the pane says it.
    pub(crate) withheld: Option<ConnectFailure>,
}

impl LoginHops {
    /// What `ssh -G` said for a host on the way, if its host key is really
    /// checked; otherwise `None`, and the reason is noted for the pane.
    /// `hop` is the jump host it is, `None` for the target. The one place
    /// where a secret is held back for a host key, for every host.
    pub(super) fn checked(
        &mut self,
        configured: Option<Configured>,
        hop: Option<HopAt>,
    ) -> Option<Configured> {
        let weakness = match &configured {
            None => Some(HostKeyWeakness::SettingsUnread),
            Some(found) => found.weakened,
        };
        match weakness {
            None => configured,
            Some(weakness) => {
                if self.withheld.is_none() {
                    self.withheld = Some(ConnectFailure::SecretWithheld { hop, weakness });
                }
                None
            }
        }
    }
}

/// What was made ready for a login with a chosen key where the user's own
/// SSH settings would offer others too ([`SshHost::settle_keys`]).
#[derive(Default)]
pub(super) struct SettledKeys {
    /// The configuration of the `ssh` to the target with its key alone.
    pub(super) target: Option<PrivateConfig>,
    /// The same for each jump host, by its place; shorter or empty where
    /// none has one.
    pub(super) hops: Vec<Option<PrivateConfig>>,
    /// The log of a login to the target that goes as the settings say.
    pub(super) log: Option<LoginLog>,
}

impl SshHost {
    /// Whether any login on the way is one with a chosen key: only such a
    /// way can ask what is to happen to other keys.
    pub(crate) fn asks_about_keys(&self) -> bool {
        self.chosen_key()
            || self
                .profile
                .jumps
                .iter()
                .any(|jump| jump.auth == SshAuth::Key)
    }

    /// The jump host at this place as a message names it.
    pub(super) fn hop_at(&self, index: usize) -> Option<HopAt> {
        let jump = self.profile.jumps.get(index)?;
        Some(HopAt {
            number: u8::try_from(index + 1).ok()?,
            host: jump.host.clone(),
        })
    }

    /// The words of the `ssh` to the jump host at this place.
    pub(super) fn hop_words(
        &self,
        index: usize,
        login: &HopLogin,
        key_file: bool,
    ) -> Option<Vec<String>> {
        let jump = self.profile.jumps.get(index)?;
        let way = self.chain.ways.get(index)?.as_deref();
        let users = users_agent();
        jump_words_with(
            &self.profile,
            jump,
            &self.client,
            users,
            login,
            key_file,
            way,
        )
        .ok()
    }

    /// The program that carries the connection of one login to the target,
    /// with what this login gives each hop.
    pub(super) fn line_for(&self, logins: &[HopLogin]) -> Result<Option<String>, HostError> {
        Ok(way_lines(&self.profile, &self.client, logins)?
            .pop()
            .flatten())
    }

    /// What `ssh -G` prints for the jump host at this place with these
    /// words; `None` if it could not be asked.
    pub(super) async fn hop_dump(
        &self,
        index: usize,
        words: Option<Vec<String>>,
    ) -> Option<String> {
        let words = words?;
        let (program, options) = words.split_first()?;
        let options = options.iter().map(OsString::from).collect();
        let host = &self.profile.jumps.get(index)?.host;
        dump_by(ssh_process(program, self.client.agent), options, host).await
    }

    /// What the user's own SSH settings make of the login to each jump
    /// host, in the order of the way, as [`SshHost::configured_for_login`]
    /// says it for the target: with a stand-in for a chosen key. `None` for
    /// one that could not be asked.
    pub(super) async fn hops_for_login(&self) -> Vec<Option<String>> {
        let mut dumps = Vec::with_capacity(self.profile.jumps.len());
        for index in 0..self.profile.jumps.len() {
            let words = self.with_stand_in(index, &HopLogin::default());
            dumps.push(self.hop_dump(index, words).await);
        }
        dumps
    }

    /// The words for a hop with [`STAND_IN_KEY`] in the place of its key
    /// file, if it logs in with one.
    fn with_stand_in(&self, index: usize, login: &HopLogin) -> Option<Vec<String>> {
        let mut words = self.hop_words(index, login, false)?;
        if self.profile.jumps.get(index)?.auth == SshAuth::Key {
            words.extend(["-i".to_owned(), STAND_IN_KEY.to_owned()]);
        }
        Some(words)
    }

    /// Whether anything on the way forwards an agent, from what `ssh -G`
    /// said for the target and for each jump host; `None` where one of them
    /// could not be asked: not known is not allowed.
    pub(super) fn way_forwards_agent(
        target: Option<&str>,
        hops: &[Option<String>],
    ) -> Option<bool> {
        std::iter::once(target)
            .chain(hops.iter().map(Option::as_deref))
            .try_fold(false, |any, dump| {
                dump.map(|dump| any || config_forwards_agent(dump))
            })
    }

    /// The configuration for a login to the jump host at this place with
    /// its key file alone ([`SshHost::only_chosen`] for the target).
    async fn only_chosen_at_hop(
        &self,
        index: usize,
        dump: &str,
        runtime: Option<&RuntimeDir>,
    ) -> Result<PrivateConfig, OnlyChosenBlocked> {
        let text = crate::other_keys::private_config(dump)?;
        let runtime = runtime.ok_or(OnlyChosenBlocked::NoPlace)?;
        let config =
            PrivateConfig::write(runtime, &text).map_err(|_| OnlyChosenBlocked::NoPlace)?;
        let words = self.with_stand_in(index, &HopLogin::new(Some(&config), None));
        match self.hop_dump(index, words).await {
            Some(back) if crate::other_keys::same_but_keys(dump, &back) => Ok(config),
            _ => Err(OnlyChosenBlocked::NotCarried),
        }
    }

    /// A login with a chosen key offers that key alone, at the target and at
    /// every jump host with a key file. If the user's settings add another
    /// (`IdentityFile`) for any of them, or cannot be read, the user chooses
    /// in the pane what is to happen (`crate::other_keys`), once for the
    /// whole way; nothing starts before the answer, so that no key comes out
    /// of the vault for it.
    ///
    /// `control_path` is the path of the socket of this login, as its `ssh`
    /// is given it: never one made from a name.
    pub(super) async fn settle_keys(
        &self,
        control_path: &str,
        target: Option<&str>,
        hops: &[Option<String>],
        keys: &KeysWay,
    ) -> Result<SettledKeys, HostError> {
        let offers = |dump: Option<&str>, chosen: Option<&str>| {
            dump.is_none_or(|dump| config_offers_other_keys(dump, chosen))
        };
        // The key file each login is given: its own, for its own settings.
        // A key of Mimir's lies where no settings name it.
        let target_key = (self.profile.auth == SshAuth::Key).then_some(&*self.profile.key_path);
        let hop_key = |index: usize| Some(&*self.profile.jumps[index].key_path);
        let at_target = self.chosen_key() && offers(target, target_key);
        let at_hops: Vec<usize> = (0..hops.len())
            .filter(|index| {
                self.profile.jumps[*index].auth == SshAuth::Key
                    && offers(hops[*index].as_deref(), hop_key(*index))
            })
            .collect();
        if !at_target && at_hops.is_empty() {
            return Ok(SettledKeys::default());
        }
        let dumps: Vec<(Option<&str>, Option<&str>)> = at_target
            .then_some((target, target_key))
            .into_iter()
            .chain(
                at_hops
                    .iter()
                    .map(|index| (hops[*index].as_deref(), hop_key(*index))),
            )
            .collect();
        let mut offered: Vec<String> = Vec::new();
        for (dump, chosen) in &dumps {
            for path in dump.map_or_else(Vec::new, |dump| offered_keys(dump, *chosen)) {
                if !offered.contains(&path) {
                    offered.push(path);
                }
            }
        }
        let ask = |blocked| {
            Err(HostError::Unreached(ConnectFailure::OtherKeys {
                offered,
                blocked,
                hops: at_hops
                    .iter()
                    .filter_map(|index| self.hop_at(*index))
                    .collect(),
            }))
        };
        if keys.answer == Some(OtherKeysAnswer::AsConfigured) {
            // Without a place for the log the login goes all the same, and
            // which key got in is not known. The log is that of the target:
            // of a jump host Mimir claims nothing.
            let runtime = keys.runtime.as_ref().filter(|_| at_target);
            return Ok(SettledKeys {
                log: runtime.and_then(|runtime| LoginLog::open(runtime).ok()),
                ..SettledKeys::default()
            });
        }
        if dumps.iter().any(|(dump, _)| dump.is_none()) {
            return ask(Some(OnlyChosenBlocked::SettingsUnread));
        }
        let runtime = keys.runtime.as_ref();
        let mut settled = SettledKeys::default();
        if let Some(dump) = target.filter(|_| at_target) {
            match self.only_chosen(control_path, dump, runtime).await {
                Ok(config) => settled.target = Some(config),
                Err(blocked) => return ask(Some(blocked)),
            }
        }
        settled.hops.resize_with(hops.len(), || None);
        for index in &at_hops {
            let Some(dump) = hops[*index].as_deref() else {
                continue;
            };
            match self.only_chosen_at_hop(*index, dump, runtime).await {
                Ok(config) => settled.hops[*index] = Some(config),
                Err(blocked) => return ask(Some(blocked)),
            }
        }
        match keys.answer {
            Some(_) => Ok(settled),
            // Asked only whether the chosen keys alone could be done here;
            // nothing of it stays.
            None => ask(None),
        }
    }

    /// Who may get a stored secret when the connection of this place is
    /// made: every `ssh` of the way whose place is among `kept`, the one to
    /// the host itself and the ones to its jump hosts. One is left out where
    /// the way of logging in asks for no secret (the agent), where `ssh -G`
    /// cannot be asked or says that host keys are not really checked
    /// ([`weakness_in`]): a host key that is not the known one must stop a
    /// connection before any secret is given. What was withheld for that
    /// comes back beside the hops, for the pane to say why
    /// ([`ConnectFailure::SecretWithheld`]).
    pub(crate) async fn login_hops(
        &self,
        place: &Place,
        kept: &[SecretSlot],
        home: Option<&Path>,
    ) -> LoginHops {
        let mut found = LoginHops::default();
        let profile = &self.profile;
        if kept.contains(&SecretSlot::Login) {
            if let Some(asks) = asks_of(profile.auth, &profile.key_path, home) {
                // Asked with the way a call over this connection is given:
                // that of a connection this run made, or none.
                let mut words = self.options_on(&self.way_over(place.carrier));
                words.extend(self.making());
                let configured = configured_by(self.client.process(), words, &profile.host).await;
                if let Some(configured) = found.checked(configured, None) {
                    found.hops.push(Hop {
                        slot: SecretSlot::Login,
                        user: profile.user.clone(),
                        hosts: names_in_question(&configured, &profile.host),
                        asks,
                        away: 0,
                    });
                }
            }
        }
        for (index, jump) in profile.jumps.iter().enumerate() {
            let slot = SecretSlot::of_jump(jump.slot);
            if !kept.contains(&slot) {
                continue;
            }
            let Some(asks) = asks_of(jump.auth, &jump.key_path, home) else {
                continue;
            };
            let words = self.hop_words(index, &HopLogin::default(), true);
            let configured = self
                .hop_dump(index, words)
                .await
                .and_then(|dump| read_configured(dump.as_bytes()));
            if let Some(configured) = found.checked(configured, self.hop_at(index)) {
                found.hops.push(Hop {
                    slot,
                    user: jump.way_hop(&profile.user).user,
                    hosts: names_in_question(&configured, &jump.host),
                    asks,
                    // The last jump host is one away from the login.
                    away: profile.jumps.len() - index,
                });
            }
        }
        found
    }
}

#[cfg(test)]
#[path = "chain_tests.rs"]
pub(super) mod tests;
