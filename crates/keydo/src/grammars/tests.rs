use std::process::Command;

use tempfile::TempDir;

use super::*;

#[test]
fn grammars_that_failed_share_their_advice_once() {
    let empty = |path: &str| GrammarToolsError::EmptyGrammarDir {
        path: PathBuf::from(path),
        location: location!(),
    };
    let errors = [("rust", empty("/g/rust")), ("toml", empty("/g/toml"))];

    assert_eq!(
        failures("build", &errors),
        "Could not build rust (1/2): The grammar directory \"/g/rust\" is empty\n\
             Could not build toml (2/2): The grammar directory \"/g/toml\" is empty\n\
             Fetch the grammar with `kdc --grammar --fetch LANGUAGE`.\n"
    );
}

#[test]
fn a_failed_command_says_why_on_one_line() {
    let git = "From https://example.com/a\nfatal: write error: No space left on device\nhint: b\n";
    assert_eq!(cause(git), "fatal: write error: No space left on device");
    assert_eq!(cause("one\ntwo\n\n"), "two");
    assert_eq!(cause(""), "no error output");
}

fn run(cmd: &mut Command) {
    let status = cmd.status().expect("spawn git");
    assert!(status.success(), "git failed: {cmd:?}");
}

#[test]
fn a_damaged_repository_is_made_anew_without_touching_the_one_around_it() {
    let dir = TempDir::new().expect("temp dir");
    let upstream = dir.path().join("upstream");
    let around = dir.path().join("around");
    let grammar = around.join("target/grammar");
    fs::create_dir_all(&upstream).expect("a directory");
    fs::create_dir_all(grammar.join(".git/refs")).expect("a directory");
    init_repo_with_empty_commit(&upstream, "upstream");
    init_repo_with_empty_commit(&around, "around");
    let head = |repo: &Path| git(repo, ["rev-parse", "HEAD"]).expect("a commit");
    fs::write(upstream.join("parser.c"), "new").expect("a file");
    fs::write(grammar.join("parser.c"), "left over").expect("a file");
    run(Command::new("git").current_dir(&upstream).args(["add", "parser.c"]));
    run(Command::new("git").current_dir(&upstream).args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-q",
        "-m",
        "parser",
    ]));
    let (pinned, before) = (head(&upstream), head(&around));

    let remote = upstream.to_str().expect("a UTF-8 path").to_owned();
    fetch_revision(&grammar, &remote, &pinned).expect("fetched");

    assert_eq!(head(&grammar), pinned);
    assert_eq!(fs::read_to_string(grammar.join("parser.c")).expect("a file"), "new");
    assert_eq!(head(&around), before);
    assert_eq!(get_remote_url(&around).as_deref(), Some("around"));
}

fn init_repo_with_empty_commit(dir: &Path, remote: &str) {
    run(Command::new("git").current_dir(dir).args(["init", "-q"]));
    run(Command::new("git").current_dir(dir).args([
        "-c",
        "user.email=t@t",
        "-c",
        "user.name=t",
        "commit",
        "--allow-empty",
        "-q",
        "-m",
        "init",
    ]));
    run(Command::new("git").current_dir(dir).args(["remote", "add", REMOTE_NAME, remote]));
}

#[test]
fn canonical_remote_treats_https_and_ssh_github_as_equal() {
    assert_eq!(
        canonical_remote("https://github.com/X/Y.git"),
        canonical_remote("ssh://git@github.com/X/Y.git"),
    );
    assert_eq!(
        canonical_remote("https://github.com/X/Y"),
        canonical_remote("ssh://git@github.com/X/Y"),
    );
}

#[test]
fn inspect_source_reports_missing_when_dir_absent() {
    let grammar = Grammar::git("x", "git@example.com:x.git", "abc");
    assert_eq!(inspect_source(&grammar).unwrap(), SourceStatus::Missing);
}

#[test]
fn inspect_source_reports_fetched_when_revision_matches() {
    let remote = "git@example.com:x.git";
    let dir = TempDir::new().unwrap();
    init_repo_with_empty_commit(dir.path(), remote);

    // Use the SHA the empty commit actually produced so the configured
    // revision resolves to what `rev-parse HEAD` returns.
    let rev = String::from_utf8(
        Command::new("git")
            .current_dir(dir.path())
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    let grammar = Grammar::git("x", remote, rev.clone());

    let resolved = inspect_source_at(&grammar, Some(dir.path())).unwrap();
    match resolved {
        SourceStatus::Fetched { revision, remote: r } => {
            assert_eq!(revision, rev);
            assert_eq!(r, remote);
        }
        other => panic!("expected Fetched, got {other:?}"),
    }
    // dir is dropped here and removed.
}

#[test]
fn inspect_source_reports_stale_when_revision_does_not_resolve() {
    let remote = "git@example.com:x.git";
    let dir = TempDir::new().unwrap();
    init_repo_with_empty_commit(dir.path(), remote);

    let grammar = Grammar::git("x", remote, "deadbeef0000000000000000000000000000aaaa");
    let resolved = inspect_source_at(&grammar, Some(dir.path())).unwrap();
    assert!(matches!(resolved, SourceStatus::Stale { .. }), "got {resolved:?}");
}

#[test]
fn inspect_source_propagates_rev_parse_failure() {
    let remote = "git@example.com:x.git";
    // Bare directory; not a git checkout, so `rev-parse HEAD` fails.
    let dir = TempDir::new().unwrap();
    let grammar = Grammar::git("x", remote, "main");
    let err = inspect_source_at(&grammar, Some(dir.path()))
        .expect_err("non-checkout dir should propagate the git failure");
    let shown = keydo_stdx::error::with_causes(&err);
    assert!(shown.contains("rev-parse HEAD"), "the cause names the command: {shown}");
}

#[test]
fn inspect_source_reports_local_missing() {
    // Path that does not exist; TempDir guarantees no parent pollution.
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("does_not_exist");
    let grammar = Grammar::local("x", path.to_string_lossy());
    assert!(matches!(inspect_source(&grammar).unwrap(), SourceStatus::LocalMissing { .. }));
}

#[test]
fn inspect_source_reports_local_present() {
    let dir = TempDir::new().unwrap();
    let grammar = Grammar::local("x", dir.path().to_string_lossy());
    assert!(matches!(inspect_source(&grammar).unwrap(), SourceStatus::Local { .. }));
}

#[test]
fn the_grammars_of_a_language_include_the_ones_embedded_in_it() {
    let runtime = GlobalRuntime::built_in().unwrap();
    let names = |languages: &[&str]| -> Vec<_> {
        let languages: Vec<_> = languages.iter().map(ToString::to_string).collect();
        of(&runtime, &languages).unwrap().into_iter().map(|it| it.name).collect()
    };
    let markdown = names(&["markdown"]);
    for grammar in ["markdown", "markdown_inline", "html", "css"] {
        assert_eq!(markdown.iter().filter(|name| *name == grammar).count(), 1, "{markdown:?}");
    }
    assert!(!markdown.contains(&"lean".to_owned()), "{markdown:?}");
    assert!(names(&[]).len() > 300);

    let unknown = of(&runtime, &["pyhton".into()]).unwrap_err();
    assert!(unknown.to_string().contains("did you mean 'python'"), "{unknown}");
}
