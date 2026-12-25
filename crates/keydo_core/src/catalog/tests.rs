use anyhow::ensure;

use super::*;
use crate::syntax::config::LanguageConfig;

#[derive(Debug, PartialEq)]
struct Snack {
    name: &'static str,
    crumbs: u32,
}

impl Entry for Snack {
    const KIND: &'static str = "snack";

    fn name(&self) -> &str {
        self.name
    }

    fn bundled() -> Vec<Self> {
        vec![Snack { name: "toast", crumbs: 9 }, Snack { name: "plum", crumbs: 0 }]
    }

    fn validate(catalog: &Catalog<Self>, _all: &Catalogs) -> anyhow::Result<()> {
        ensure!(catalog.iter().all(|snack| snack.crumbs < 100), "too many crumbs");
        Ok(())
    }
}

fn names(catalog: &Catalog<Snack>) -> Vec<&str> {
    catalog.iter().map(Entry::name).collect()
}

#[test]
fn a_kind_starts_with_its_bundled_entries_once_called_for() {
    let mut catalogs = Catalogs::new();
    assert!(catalogs.catalog::<Snack>().is_none());

    assert_eq!(names(catalogs.catalog_mut()), ["toast", "plum"]);
    assert_eq!(names(catalogs.catalog().expect("called for")), ["toast", "plum"]);
}

#[test]
fn edits_are_kept() {
    let mut catalogs = Catalogs::new();
    catalogs.catalog_mut::<Snack>().get_mut("toast").unwrap().crumbs = 3;
    catalogs.catalog_mut::<Snack>().remove("plum").unwrap();

    let snacks = catalogs.catalog::<Snack>().unwrap();
    assert_eq!(names(snacks), ["toast"]);
    assert_eq!(snacks.get("toast").unwrap().crumbs, 3);
}

#[test]
fn adding_a_taken_name_is_an_error_and_setting_it_replaces() {
    let mut snacks = Catalog::bundled();
    let error = snacks.add(Snack { name: "toast", crumbs: 1 }).unwrap_err();
    assert_eq!(error.to_string(), "There is already a snack named 'toast'");
    assert_eq!(snacks.get("toast").unwrap().crumbs, 9);

    snacks.set(Snack { name: "toast", crumbs: 1 });
    assert_eq!(snacks.get("toast").unwrap().crumbs, 1);
    assert_eq!(names(&snacks), ["plum", "toast"]);
}

#[test]
fn an_unknown_name_is_an_error_listing_the_known_ones() {
    let error = Catalog::<Snack>::bundled().get("tost").unwrap_err();
    assert_eq!(error.to_string(), "There is no snack named 'tost' (known: toast, plum)");
}

#[test]
fn validating_reports_what_the_kind_rejects() {
    let mut catalogs = Catalogs::new();
    catalogs.catalog_mut::<Snack>().get_mut("toast").unwrap().crumbs = 100;

    let error = catalogs.validate().unwrap_err();
    assert_eq!(keydo_stdx::error::with_causes(&error), "Invalid snack: too many crumbs");
}

#[test]
fn validating_reports_a_name_an_edit_made_ambiguous() {
    let mut catalogs = Catalogs::new();
    *catalogs.catalog_mut::<Snack>().get_mut("toast").unwrap() = Snack { name: "plum", crumbs: 1 };

    assert!(matches!(catalogs.validate(), Err(CatalogError::Taken { .. })));
}

#[test]
fn what_keydo_bundles_is_valid() {
    Catalogs::new().validate().unwrap();
}

#[test]
fn an_unknown_name_among_many_suggests_the_closest() {
    let languages = Catalogs::new();
    let languages = languages.catalog::<LanguageConfig>().expect("bundled");
    let error = |name| languages.get(name).unwrap_err().to_string();
    assert_eq!(error("pyhton"), "There is no language named 'pyhton'; did you mean 'python'?");
    assert_eq!(error("0123"), "There is no language named '0123'");
}
