//! What becomes of the question when a session file was made (`super::births`,
//! `super::times_of`): a host that does not know says so, and only that leaves
//! the rule to the lines of the file.

use super::*;
use crate::host::{Answer, Capabilities, FileInfo, Session, SessionSpec};

const PROJECT: &str = "-home-u-proj";
const ID: &str = "0b7d1c9e-5a3f-4c21-9d8e-7f6a5b4c3d2e";

#[derive(Clone, Copy)]
enum Says {
    Known(u64),
    DoesNotKnow,
    Fails,
    Never,
}

struct Born(Says);

impl Host for Born {
    fn name(&self) -> String {
        "born".to_owned()
    }

    fn capabilities(&self) -> Answer<'_, Capabilities> {
        Box::pin(async { Capabilities::default() })
    }

    fn open(&self, _spec: SessionSpec) -> Result<Session, HostError> {
        Err(HostError::NotSupported("start programs"))
    }

    fn sessions(&self) -> Answer<'_, Vec<String>> {
        Box::pin(async { Vec::new() })
    }

    fn end_session<'a>(&'a self, _name: &'a str) -> Answer<'a, Result<(), HostError>> {
        Box::pin(async { Ok(()) })
    }

    fn list_files<'a>(
        &'a self,
        _directory: &'a HomePath,
    ) -> Answer<'a, Result<Vec<FileInfo>, HostError>> {
        Box::pin(async {
            Ok(vec![FileInfo {
                name: format!("{ID}.jsonl"),
                modified_ms: 9,
                size: 1,
            }])
        })
    }

    fn file_born_ms<'a>(
        &'a self,
        _file: &'a HomePath,
    ) -> Answer<'a, Result<Option<u64>, HostError>> {
        Box::pin(async move {
            match self.0 {
                Says::Known(time) => Ok(Some(time)),
                Says::DoesNotKnow => Ok(None),
                Says::Fails => Err(HostError::Spawn("the disk could not be read".to_owned())),
                Says::Never => std::future::pending().await,
            }
        })
    }
}

fn session() -> PastSession {
    PastSession {
        project: PROJECT.to_owned(),
        session: ID.to_owned(),
        modified_ms: 9,
        size: 1,
        directory: None,
        last_prompt: None,
        pane: None,
        resume_line: None,
        resume_isolated: true,
    }
}

/// Fails if a host that failed to say when a file was made, or did not in
/// time, counts as one that does not know: the session would resume by the
/// word of its own lines.
#[tokio::test(start_paused = true)]
async fn a_question_that_failed_counts_as_made_before_everything() {
    let sessions = [session(), session()];
    let began = [Some(5), None];
    for (says, wanted) in [
        (Says::Known(7), Some(7)),
        (Says::DoesNotKnow, None),
        (Says::Fails, Some(0)),
        (Says::Never, Some(0)),
    ] {
        let born = births(&Born(says), &sessions, &began).await;
        // Without a beginning nobody is asked: isolated in any case.
        assert_eq!(born, [wanted, None]);
    }
    let name = format!("{ID}.jsonl");
    for (says, wanted) in [(Says::DoesNotKnow, None), (Says::Fails, Some(0))] {
        let times = times_of(&Born(says), PROJECT, &name, Some(5)).await;
        assert_eq!(times.expect("listed").born_ms, wanted);
    }
}
