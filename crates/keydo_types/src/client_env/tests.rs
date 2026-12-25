use super::*;

#[test]
fn a_debugged_environment_shows_no_values() {
    let env = ClientEnv::from_iter([("API_TOKEN", "hunter2")]);
    assert_eq!(format!("{env:?}"), "ClientEnv { len: 1, .. }");
}

#[test]
fn an_environment_is_sent_as_its_map() {
    let vars = [("HOME", "/home/me"), ("TERM", "xterm")];
    let env = ClientEnv::from_iter(vars);
    let map: BTreeMap<OsString, OsString> =
        vars.iter().map(|&(name, value)| (name.into(), value.into())).collect();
    let bytes = rmp_serde::to_vec(&env).unwrap();
    assert_eq!(bytes, rmp_serde::to_vec(&map).unwrap());
    let sent: ClientEnv = rmp_serde::from_slice(&bytes).unwrap();
    assert_eq!(sent.get("TERM"), Some(OsStr::new("xterm")));
}
