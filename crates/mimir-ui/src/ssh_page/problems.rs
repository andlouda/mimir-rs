//! What is wrong with a field of a profile or with a port forward, in the
//! words of the page "SSH".

use mimir_proto::ssh::{HopPart, SshField, SshFieldProblem, SshProblem};
use mimir_proto::ForwardProblem;
use rust_i18n::t;

/// What the page says about a problem, right under its field.
pub fn problem_text(problem: SshFieldProblem) -> String {
    // The fields of every jump host are said as those of a host.
    let problem = SshFieldProblem {
        field: match problem.field.hop() {
            Some((_, HopPart::Host)) => SshField::Host,
            Some((_, HopPart::Port)) => SshField::Port,
            Some((_, HopPart::User)) => SshField::User,
            Some((_, HopPart::KeyPath)) => SshField::KeyPath,
            None => problem.field,
        },
        ..problem
    };
    match problem.problem {
        SshProblem::TooLong { max } => t!("ssh.problem_too_long", max = max).into_owned(),
        SshProblem::TooMany { max } => t!("ssh.problem_too_many_hops", max = max).into_owned(),
        SshProblem::Twice => t!("ssh.problem_hop_twice").into_owned(),
        SshProblem::Missing => match problem.field {
            SshField::Name => t!("ssh.problem_missing_name").into_owned(),
            SshField::Host => t!("ssh.problem_missing_host").into_owned(),
            SshField::Port => t!("ssh.problem_missing_port").into_owned(),
            SshField::User => t!("ssh.problem_missing_user").into_owned(),
            SshField::KeyPath => t!("ssh.problem_missing_key").into_owned(),
            SshField::ShellSettings => t!("ssh.problem_missing_settings").into_owned(),
            SshField::Purpose => t!("ssh.problem_missing_purpose").into_owned(),
            SshField::LoginKey => t!("ssh.problem_missing_login_key").into_owned(),
            // Said as those of a host, above.
            SshField::JumpHost
            | SshField::JumpPort
            | SshField::JumpUser
            | SshField::JumpKeyPath
            | SshField::Hop { .. } => String::new(),
        },
        SshProblem::Invalid => match problem.field {
            SshField::Name => t!("ssh.problem_invalid_name").into_owned(),
            SshField::Host => t!("ssh.problem_invalid_host").into_owned(),
            SshField::Port => t!("ssh.problem_invalid_port").into_owned(),
            SshField::User => t!("ssh.problem_invalid_user").into_owned(),
            SshField::KeyPath | SshField::ShellSettings => {
                t!("ssh.problem_invalid_path").into_owned()
            }
            // Only the two kinds there are can be chosen.
            SshField::Purpose => t!("ssh.problem_missing_purpose").into_owned(),
            SshField::LoginKey => t!("ssh.problem_invalid_login_key").into_owned(),
            // Said as those of a host, above.
            SshField::JumpHost
            | SshField::JumpPort
            | SshField::JumpUser
            | SshField::JumpKeyPath
            | SshField::Hop { .. } => String::new(),
        },
    }
}

/// Why a forward was not opened, in the words of the page.
pub fn forward_problem_text(problem: ForwardProblem) -> String {
    match problem {
        ForwardProblem::NotConnected => t!("ssh.forward_problem_not_connected"),
        ForwardProblem::LocalPort => t!("ssh.forward_problem_local_port"),
        ForwardProblem::RemotePort => t!("ssh.forward_problem_remote_port"),
        ForwardProblem::RemoteHost => t!("ssh.forward_problem_remote_host"),
        ForwardProblem::PortTaken => t!("ssh.forward_problem_port_taken"),
        ForwardProblem::TooMany => t!("ssh.forward_problem_too_many"),
        ForwardProblem::Refused => t!("ssh.forward_problem_refused"),
        ForwardProblem::UnknownProfile
        | ForwardProblem::NotSupported
        | ForwardProblem::NotForwarded => t!("ssh.forward_problem_other"),
    }
    .into_owned()
}
