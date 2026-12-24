use crate::syntax::config::Grammar;
use crate::syntax::config::LanguageConfig;
use crate::syntax::config::Queries;
use crate::syntax::config::bundled::blank;
use crate::syntax::config::bundled::blocks;
use crate::syntax::config::bundled::extensions;
use crate::syntax::config::bundled::files;
use crate::syntax::config::bundled::query;
use crate::syntax::config::bundled::spaces;
use crate::syntax::config::bundled::strings;
use crate::syntax::config::bundled::xml_grammar;

pub(super) fn languages() -> Vec<LanguageConfig> {
    vec![
        LanguageConfig {
            name: "xit".into(),
            grammar: Some(Grammar::git(
                "xit",
                "https://github.com/synaptiko/tree-sitter-xit",
                "7d7902456061bc2ad21c64c44054f67b5515734c",
            )),
            file_types: extensions(&["xit"]),
            injection_regex: Some("xit".into()),
            queries: Queries { highlights: query!(highlights: "xit"), ..Queries::default() },
            indent: spaces(4),
            ..blank()
        },
        LanguageConfig {
            name: "xml".into(),
            grammar: Some(xml_grammar()),
            file_types: files(
                &[
                    "ascx",
                    "atom",
                    "axaml",
                    "axml",
                    "bpmn",
                    "checkstyle",
                    "cpt",
                    "csl",
                    "dita",
                    "ditamap",
                    "dtml",
                    "fods",
                    "fodt",
                    "fxml",
                    "gir",
                    "glif",
                    "gml",
                    "gpx",
                    "iml",
                    "isml",
                    "itermcolors",
                    "jmx",
                    "kml",
                    "launch",
                    "menu",
                    "mobileconfig",
                    "mpd",
                    "musicxml",
                    "mxml",
                    "ncx",
                    "nuspec",
                    "opml",
                    "osc",
                    "osm",
                    "plist",
                    "policy",
                    "pproj",
                    "pt",
                    "publishsettings",
                    "pubxml",
                    "rbxlx",
                    "rbxmx",
                    "resx",
                    "rng",
                    "rss",
                    "shproj",
                    "smil",
                    "storyboard",
                    "sublime-snippet",
                    "svg",
                    "terminal",
                    "tld",
                    "tmx",
                    "ui",
                    "vcxproj",
                    "wixproj",
                    "wsdl",
                    "wxi",
                    "wxs",
                    "xaml",
                    "xbl",
                    "xib",
                    "xlf",
                    "xliff",
                    "xml",
                    "xmp",
                    "xoml",
                    "xpdl",
                    "xrc",
                    "xsd",
                    "xsl",
                    "xul",
                ],
                &[
                    "*.csproj.user",
                    "*.pubxml.user",
                    "*.vbproj.user",
                    "*.vcxproj.filters",
                    "*.tm[Ll]anguage",
                    "*.tm[Pp]references",
                    "*.tm[Tt]heme",
                ],
            ),
            injection_regex: Some("xml".into()),
            queries: Queries {
                highlights: query!(highlights: "xml"),
                injections: query!(injections: "xml"),
                indents: query!(indents: "xml"),
                textobjects: query!(textobjects: "xml"),
                ..Queries::default()
            },
            indent: spaces(2),
            block_comment_tokens: blocks(&[("<!--", "-->")]),
            ..blank()
        },
        LanguageConfig {
            name: "xtc".into(),
            grammar: Some(Grammar::git(
                "xtc",
                "https://github.com/Alexis-Lapierre/tree-sitter-xtc",
                "7bc11b736250c45e25cfb0215db2f8393779957e",
            )),
            file_types: extensions(&["xtc", "xpc", "xoa"]),
            queries: Queries { highlights: query!(highlights: "xtc"), ..Queries::default() },
            comment_tokens: strings(&[";"]),
            ..blank()
        },
        LanguageConfig {
            name: "xwiki".into(),
            grammar: Some(Grammar::git(
                "xwiki",
                "https://github.com/battesonb/tree-sitter-xwiki",
                "58010c62c63fabbf5a94762bfa8849d4733d1f6c",
            )),
            file_types: extensions(&["xwiki"]),
            injection_regex: Some("xwiki".into()),
            queries: Queries {
                highlights: query!(highlights: "xwiki"),
                injections: query!(injections: "xwiki"),
                ..Queries::default()
            },
            indent: spaces(2),
            ..blank()
        },
    ]
}
