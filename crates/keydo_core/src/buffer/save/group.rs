//! What runs once a write is done, and the one notification a save of many buffers sends.

use std::sync::Arc;

use parking_lot::Mutex;

use super::AfterSave;
use super::SaveBufferError;
use super::failed;
use crate::dispatch::DispatchBus;
use crate::notification::Notification;
use crate::notification::UserNotification;

/// What runs once a write is done, gathered from every save request the write took over.
#[derive(Default)]
pub(crate) struct AfterWrite {
    /// Run in order once the snapshot is written.
    then: Vec<AfterSave>,
    members: Vec<GroupMember>,
    /// Asked for on its own, so what goes wrong is reported on its own.
    alone: bool,
}

impl AfterWrite {
    pub(crate) fn alone(then: Option<AfterSave>) -> Self {
        Self { then: then.into_iter().collect(), members: Vec::new(), alone: true }
    }

    fn member(member: GroupMember) -> Self {
        Self { then: Vec::new(), members: vec![member], alone: false }
    }

    /// Takes over `later`'s, to run after its own.
    pub(crate) fn merge(&mut self, later: Self) {
        self.then.extend(later.then);
        self.members.extend(later.members);
        self.alone |= later.alone;
    }

    /// Reports that the file named `name` is written without its format, and `why`.
    pub(crate) fn unformatted(&mut self, name: &str, why: &str, dispatch: &DispatchBus) {
        tracing::warn!(file = name, "saving unformatted: {why}");
        if self.alone {
            let message = format!("{name} not formatted: {why}");
            dispatch.dispatch_event::<UserNotification>(Notification::warning(message));
        }
        for member in &mut self.members {
            member.unformatted = Some(why.to_owned());
        }
    }

    /// Reports that the save of the file named `name` was dropped unwritten for a reload, and
    /// drops every continuation.
    pub(crate) fn discarded(self, name: &str, dispatch: &DispatchBus) {
        tracing::warn!(file = name, "a reload dropped a save");
        if self.alone {
            let message = format!("Not saved: {name} was reloaded from disk");
            dispatch.dispatch_event::<UserNotification>(Notification::warning(message));
        }
    }

    /// Drops the continuations, keeping what reports the outcome.
    pub(crate) fn drop_continuations(&mut self) {
        self.then.clear();
    }

    pub(crate) fn succeeded(self, dispatch: &DispatchBus) {
        for member in self.members {
            member.report(Outcome::Saved);
        }
        for then in self.then {
            then.send(dispatch);
        }
    }

    /// Reports `err` and drops every continuation.
    pub(crate) fn failed(self, err: SaveBufferError, dispatch: &DispatchBus) {
        if self.alone {
            failed(dispatch, &err);
        } else {
            tracing::error!("Save failed: {err:#}");
        }
        for member in self.members {
            member.report(Outcome::Failed(err.to_string()));
        }
    }
}

/// Saves asked for together, reported in one notification once the last is done.
pub(crate) struct SaveGroup {
    tally: Mutex<Tally>,
    dispatch: DispatchBus,
}

#[derive(Default)]
struct Tally {
    total: usize,
    remaining: usize,
    saved: usize,
    unformatted: Vec<String>,
    unsaved: Vec<String>,
}

impl SaveGroup {
    /// One continuation for each file of `names`, reported together through `dispatch`.
    pub(crate) fn of(names: Vec<String>, dispatch: DispatchBus) -> Vec<AfterWrite> {
        let total = names.len();
        let tally = Tally { total, remaining: total, ..Tally::default() };
        let group = Arc::new(Self { tally: Mutex::new(tally), dispatch });
        names
            .into_iter()
            .map(|name| {
                let group = Arc::clone(&group);
                AfterWrite::member(GroupMember { group, name, unformatted: None, outcome: None })
            })
            .collect()
    }

    fn report(&self, name: &str, unformatted: Option<String>, outcome: Outcome) {
        let mut tally = self.tally.lock();
        tally.remaining -= 1;
        match outcome {
            Outcome::Saved => tally.saved += 1,
            Outcome::Failed(err) => tally.unsaved.push(format!("{name} ({err})")),
            Outcome::Discarded => tally.unsaved.push(format!("{name} (reloaded from disk)")),
        }
        if let Some(why) = unformatted {
            tally.unformatted.push(format!("{name} ({why})"));
        }
        if tally.remaining == 0 {
            self.dispatch.dispatch_event::<UserNotification>(tally.summary());
        }
    }
}

impl Tally {
    fn summary(&self) -> Notification {
        let files = |count: usize| match count {
            1 => "1 file".to_owned(),
            count => format!("{count} files"),
        };
        let mut message = if self.saved == self.total {
            format!("Saved {}", files(self.total))
        } else {
            format!("Saved {} of {}", self.saved, files(self.total))
        };
        if !self.unformatted.is_empty() {
            message.push_str(&format!("; not formatted: {}", self.unformatted.join(", ")));
        }
        if !self.unsaved.is_empty() {
            message.push_str(&format!("; not saved: {}", self.unsaved.join(", ")));
            return Notification::error(message);
        }
        if !self.unformatted.is_empty() {
            return Notification::warning(message);
        }
        Notification::info(message)
    }
}

enum Outcome {
    Saved,
    Failed(String),
    /// Dropped unwritten, as a reload drops a queued save.
    Discarded,
}

/// One file of a [`SaveGroup`], reported exactly once: when written, failed or dropped.
struct GroupMember {
    group: Arc<SaveGroup>,
    name: String,
    unformatted: Option<String>,
    /// Set just before it drops.
    outcome: Option<Outcome>,
}

impl GroupMember {
    fn report(mut self, outcome: Outcome) {
        self.outcome = Some(outcome);
    }
}

impl Drop for GroupMember {
    fn drop(&mut self) {
        let outcome = self.outcome.take().unwrap_or(Outcome::Discarded);
        self.group.report(&self.name, self.unformatted.take(), outcome);
    }
}
