use super::*;

fn key(name: &str, root: &str) -> ServerKey {
    ServerKey { name: name.into(), root: PathBuf::from(root) }
}

fn busy(title: &str, percentage: Option<u32>) -> State {
    State::Loading { activity: Some(Activity { title: title.into(), percentage }) }
}

#[test]
fn a_server_that_is_up_but_still_indexing_is_not_ready() {
    assert!(State::Starting.is_loading());
    assert!(State::Loading { activity: None }.is_loading());
    assert!(busy("Indexing", Some(42)).is_loading());
    assert!(!State::Ready.is_loading());
    assert!(!State::Failed("no manifest".into()).is_loading());
}

#[test]
fn the_worse_state_wins_when_one_server_runs_for_two_roots() {
    let shared = ServerStates::default();
    shared.set(key("rust-analyzer", "/a"), SessionId(1), State::Ready);
    shared.set(key("rust-analyzer", "/b"), SessionId(1), busy("Indexing", Some(10)));

    let folded = shared.worst_by_name();
    assert_eq!(folded.len(), 1, "one name, one line");
    assert_eq!(folded[0].1, busy("Indexing", Some(10)), "busy is worse than ready");
}

#[test]
fn failure_outranks_every_other_state() {
    let shared = ServerStates::default();
    shared.set(key("rust-analyzer", "/a"), SessionId(1), State::Ready);
    shared.set(key("rust-analyzer", "/b"), SessionId(1), State::Failed("no manifest".into()));
    assert!(matches!(shared.worst_by_name()[0].1, State::Failed(_)));
}

#[test]
fn several_servers_each_get_a_line() {
    let shared = ServerStates::default();
    for name in ["zls", "ts-ls", "rust-analyzer", "gopls"] {
        shared.set(key(name, "/a"), SessionId(1), State::Ready);
    }

    let names: Vec<String> = shared.worst_by_name().into_iter().map(|(name, _)| name).collect();
    assert_eq!(names, ["gopls", "rust-analyzer", "ts-ls", "zls"], "one line each, by name");
}

#[test]
fn a_replaced_session_takes_nothing_with_it_when_it_ends() {
    let shared = ServerStates::default();
    let key = key("rust-analyzer", "/w");

    shared.set(key.clone(), SessionId(1), State::Ready);
    shared.set(key.clone(), SessionId(2), State::Starting);
    shared.remove(&key, SessionId(1));

    assert_eq!(shared.state_of(&key), Some(State::Starting), "the new session is untouched");

    shared.remove(&key, SessionId(2));
    assert!(!shared.is_running(&key), "its own session ending does clear it");
    assert!(shared.worst_by_name().is_empty(), "and it stops being reported");
}
