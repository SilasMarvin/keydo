//! The servers every editor can run, once they are installed.
//!
//! Most are ported from Helix's `languages.toml`, as of
//! `ffcec2edeb996a0169ca50e5d3e707cf1a1fb4b4`. A language runs the ones it names; the others are
//! here to be named.

use std::time::Duration;

use serde_json::json;

use crate::config::LEAN;
use crate::config::RUST_ANALYZER;
use crate::config::ServerConfig;

// The outermost marker comes first, so a package opens in its monorepo.
const JAVASCRIPT: &[&str] = &[
    "{package-lock.json,yarn.lock,pnpm-lock.yaml,bun.lock,bun.lockb}",
    "tsconfig.json",
    "jsconfig.json",
    "package.json",
];
const PYTHON: &[&str] =
    &["{uv.lock,poetry.lock}", "pyrightconfig.json", "pyproject.toml", "setup.py"];

pub(super) fn servers() -> Vec<ServerConfig> {
    vec![
        rust_analyzer(),
        lean(),
        ServerConfig {
            settings: json!({
                "actions-language-server": {
                    "sessionToken": ""
                }
            }),
            ..server("actions-language-server", "actions-languageserver", &["--stdio"], &[])
        },
        server(
            "ada-gpr-language-server",
            "ada_language_server",
            &["--language-gpr"],
            &["alire.toml"],
        ),
        server("ada-language-server", "ada_language_server", &[], &["alire.toml"]),
        server("als", "als", &[], &[]),
        server("amber-lsp", "amber-lsp", &[], &[]),
        server("ameba-ls", "ameba-ls", &[], &["shard.lock", "shard.yml"]),
        server(
            "angular",
            "ngserver",
            &["--stdio", "--tsProbeLocations", ".", "--ngProbeLocations", "."],
            &["angular.json"],
        ),
        server("ansible-language-server", "ansible-language-server", &["--stdio"], &[]),
        server("asm-lsp", "asm-lsp", &[], &[]),
        ServerConfig {
            settings: json!({
                "typescript": {
                    "tsdk": "node_modules/typescript/lib"
                }
            }),
            ..server("astro-ls", "astro-ls", &["--stdio"], &[])
        },
        server("awk-language-server", "awk-language-server", &[], &[]),
        ServerConfig {
            settings: json!({}),
            ..server("basedpyright", "basedpyright-langserver", &["--stdio"], PYTHON)
        },
        server("bash-language-server", "bash-language-server", &["start"], &[]),
        server("bass", "bass", &["--lsp"], &[]),
        server("beancount-language-server", "beancount-language-server", &[], &[]),
        server("bicep-langserver", "bicep-langserver", &[], &[]),
        server("biome-lsp-proxy", "biome", &["lsp-proxy"], &[]),
        server("bitbake-language-server", "bitbake-language-server", &[], &[]),
        server("blueprint-compiler", "blueprint-compiler", &["lsp"], &[]),
        server("buck2", "buck2", &["lsp"], &[]),
        server("buf", "buf", &["lsp", "serve", "--timeout", "0"], &[]),
        server("c3-lsp", "c3-lsp", &[], &["project.json"]),
        server("cairo-language-server", "cairo-language-server", &[], &[]),
        server("circom-lsp", "circom-lsp", &[], &["package.json"]),
        server("cl-lsp", "cl-lsp", &[], &[]),
        server("clangd", "clangd", &[], &[]),
        server("clarinet", "clarinet", &["lsp"], &["Clarinet.toml"]),
        server(
            "clojure-lsp",
            "clojure-lsp",
            &[],
            &["project.clj", "build.boot", "deps.edn", "shadow-cljs.edn"],
        ),
        server("cmake-language-server", "cmake-language-server", &[], &[]),
        server(
            "codeql",
            "codeql",
            &["execute", "language-server", "--check-errors=ON_CHANGE"],
            &[],
        ),
        server("commit-lsp", "commit-lsp", &["run"], &[]),
        server("crystalline", "crystalline", &["--stdio"], &["shard.lock", "shard.yml"]),
        server(
            "cs",
            "cs",
            &["launch", "--contrib", "smithy-language-server", "--", "0"],
            &["smithy-build.json"],
        ),
        server("csharp-ls", "csharp-ls", &[], &["*.slnx", "*.sln", "*.csproj"]),
        server("cuelsp", "cue", &["lsp", "serve"], &["cue.mod"]),
        server("dart", "dart", &["language-server", "--client-id=keydo"], &["pubspec.yaml"]),
        server("debian-lsp", "debian-lsp", &[], &[]),
        ServerConfig {
            settings: json!({
                "deno": {
                    "enable": true
                }
            }),
            ..server("deno", "deno", &["lsp"], &["deno.lock", "deno.json", "deno.jsonc"])
        },
        server("dhall-lsp-server", "dhall-lsp-server", &[], &[]),
        server("djlsp", "djlsp", &[], &["manage.py"]),
        server(
            "docker-compose-langserver",
            "docker-compose-langserver",
            &["--stdio"],
            &["docker-compose.yaml", "docker-compose.yml", "compose.yaml", "compose.yml"],
        ),
        server(
            "docker-langserver",
            "docker-langserver",
            &["--stdio"],
            &["Dockerfile", "Containerfile"],
        ),
        server(
            "docker-language-server",
            "docker-language-server",
            &["start", "--stdio"],
            &[
                "Dockerfile",
                "Containerfile",
                "docker-compose.yaml",
                "docker-compose.yml",
                "compose.yaml",
                "compose.yml",
            ],
        ),
        server("dot-language-server", "dot-language-server", &["--stdio"], &[]),
        server("drools-lsp", "drools-lsp", &[], &["pom.xml", ".git"]),
        server("dts-lsp", "dts-lsp", &[], &[]),
        server("earthlyls", "earthlyls", &[], &["Earthfile"]),
        server("ebnfer", "ebnfer", &[], &[]),
        server("eiffel-language-server", "eiffel-language-server", &[], &[]),
        ServerConfig {
            settings: json!({
                "elixirLS": {
                    "dialyzerEnabled": false
                }
            }),
            ..server("elixir-ls", "elixir-ls", &[], &["mix.lock", "mix.exs"])
        },
        server("elm-language-server", "elm-language-server", &[], &["elm.json"]),
        server("elp", "elp", &["server"], &["rebar.lock", "rebar.config"]),
        server("elvish", "elvish", &["-lsp"], &[]),
        server("ember-language-server", "ember-language-server", &["--stdio"], JAVASCRIPT),
        server("erlang-ls", "erlang_ls", &[], &["rebar.lock", "rebar.config"]),
        server("expert", "expert", &["--stdio"], &["mix.lock", "mix.exs"]),
        server("fennel-ls", "fennel-ls", &[], &[]),
        server("fish-lsp", "fish-lsp", &["start"], &[]),
        server("forc", "forc", &["lsp"], &["Forc.lock", "Forc.toml"]),
        server("forth-lsp", "forth-lsp", &[], &[]),
        server("fortls", "fortls", &["--lowercase_intrinsics"], &["fpm.toml"]),
        ServerConfig {
            settings: json!({
                "AutomaticWorkspaceInit": true
            }),
            ..server("fsharp-ls", "fsautocomplete", &[], &["*.slnx", "*.sln", "*.fsproj"])
        },
        server("ghostty-ls", "ghostty-ls", &[], &[]),
        server("gitlab-ci-ls", "gitlab-ci-ls", &[], &[]),
        server("gleam", "gleam", &["lsp"], &["gleam.toml"]),
        server("glsl_analyzer", "glsl_analyzer", &[], &[]),
        server("glsld", "glsld", &["--stdio"], &[]),
        server("godot", "ncat", &["127.0.0.1", "6005"], &["project.godot"]),
        ServerConfig {
            settings: json!({
                "command": [
                    "golangci-lint",
                    "run",
                    "--output.json.path=stdout",
                    "--show-stats=false",
                    "--issues-exit-code=1"
                ]
            }),
            ..server("golangci-lint-lsp", "golangci-lint-langserver", &[], &["go.work", "go.mod"])
        },
        ServerConfig {
            settings: json!({
                "hints": {
                    "assignVariableTypes": true,
                    "compositeLiteralFields": true,
                    "constantValues": true,
                    "functionTypeParameters": true,
                    "parameterNames": true,
                    "rangeVariableTypes": true
                }
            }),
            ..server("gopls", "gopls", &[], &["go.work", "go.mod"])
        },
        server("graphql-language-service", "graphql-lsp", &["server", "-m", "stream"], &[]),
        server("hare-lsp", "hare-lsp", &["-S"], &[]),
        server("harper-ls", "harper-ls", &["--stdio"], &[]),
        server(
            "haskell-language-server",
            "haskell-language-server-wrapper",
            &["--lsp"],
            &["hie.yaml", "cabal.project", "stack.yaml", "Setup.hs"],
        ),
        server("hdls", "hdls", &[], &[]),
        server("helm_ls", "helm_ls", &["serve"], &["Chart.yaml"]),
        server("hyprls", "hyprls", &[], &["hyprland.conf"]),
        server("hyuga", "hyuga", &[], &["pyproject.toml"]),
        server("idris2-lsp", "idris2-lsp", &[], &[]),
        server(
            "intelephense",
            "intelephense",
            &["--stdio"],
            &["composer.lock", ".git", "composer.json", "index.php"],
        ),
        server(
            "jdtls",
            "jdtls",
            &[],
            &[
                "{mvnw,gradlew}",
                "{settings.gradle,settings.gradle.kts}",
                ".git",
                "pom.xml",
                "{build.gradle,build.gradle.kts}",
            ],
        ),
        server("jedi", "jedi-language-server", &[], PYTHON),
        server("jq-lsp", "jq-lsp", &[], &[]),
        server(
            "jsonnet-language-server",
            "jsonnet-language-server",
            &["-t", "--lint"],
            &["jsonnetfile.json"],
        ),
        ServerConfig {
            startup_timeout: Duration::from_secs(60),
            ..server(
                "julia",
                "julia",
                &[
                    "--startup-file=no",
                    "--history-file=no",
                    "--quiet",
                    "-e",
                    "using LanguageServer; runserver()",
                ],
                &["Manifest.toml", "Project.toml"],
            )
        },
        server("just-lsp", "just-lsp", &[], &[]),
        server("kcl-lsp", "kcl-language-server", &["server", "--stdio"], &[]),
        server("koka", "koka", &["--language-server", "--lsstdio"], &[]),
        server(
            "kotlin-language-server",
            "kotlin-language-server",
            &[],
            &["settings.gradle", "settings.gradle.kts"],
        ),
        server(
            "kotlin-lsp",
            "kotlin-lsp",
            &["--stdio"],
            &["settings.gradle", "settings.gradle.kts"],
        ),
        server("koto-ls", "koto-ls", &[], &[]),
        server("ltex-ls", "ltex-ls", &[], &[]),
        server("ltex-ls-plus", "ltex-ls-plus", &[], &[]),
        ServerConfig {
            settings: json!({
                "Lua": {
                    "hint": {
                        "enable": true,
                        "arrayIndex": "Enable",
                        "setType": true,
                        "paramName": "All",
                        "paramType": true,
                        "await": true
                    }
                }
            }),
            ..server(
                "lua-language-server",
                "lua-language-server",
                &[],
                &[".luarc.json", ".luacheckrc", ".stylua.toml", "selene.toml", ".git"],
            )
        },
        server(
            "luau",
            "luau-lsp",
            &["lsp"],
            &[
                "aftman.toml",
                "default.project.json",
                "wally.toml",
                "rokit.toml",
                "selene.toml",
                ".darklua.json",
                "foreman.toml",
                ".luaurc",
            ],
        ),
        server("markdoc-ls", "markdoc-ls", &["--stdio"], &[]),
        server("markdown-oxide", "markdown-oxide", &[], &[".marksman.toml"]),
        server("marksman", "marksman", &["server"], &[".marksman.toml"]),
        server("mesonlsp", "mesonlsp", &["--lsp"], &[]),
        ServerConfig {
            settings: json!({
                "isHttpEnabled": true,
                "metals": {
                    "inlayHints": {
                        "typeParameters": {
                            "enable": true
                        },
                        "hintsInPatternMatch": {
                            "enable": true
                        }
                    }
                }
            }),
            ..server(
                "metals",
                "metals",
                &[],
                &[
                    "build.sbt",
                    "build.sc",
                    ".scala-build",
                    "{settings.gradle,settings.gradle.kts}",
                    ".git",
                    "pom.xml",
                    "{build.gradle,build.gradle.kts}",
                ],
            )
        },
        server("millet", "millet-ls", &[], &["millet.toml"]),
        server("mint", "mint", &["tool", "ls"], &[]),
        server("mm-lsp-server", "mm-lsp-server", &[], &["set.mm"]),
        server("mm0-rs", "mm0-rs", &["server"], &[]),
        server("mojo-lsp-server", "pixi", &["run", "mojo-lsp-server"], &["pixi.lock", "pixi.toml"]),
        server("moonbit-lsp", "moonbit-lsp", &[], &["moon.mod.json"]),
        server("neocmakelsp", "neocmakelsp", &["stdio"], &[]),
        server("nginx-language-server", "nginx-language-server", &[], &["nginx.conf"]),
        server("nil", "nil", &[], &[]),
        server("nimlangserver", "nimlangserver", &[], &[]),
        server("nimlsp", "nimlsp", &[], &[]),
        server("nixd", "nixd", &[], &[]),
        server("nls", "nls", &[], &[]),
        server("nu-lint", "nu-lint", &["--lsp"], &[]),
        server("nu-lsp", "nu", &["--lsp"], &[]),
        server("ocamllsp", "ocamllsp", &[], &[]),
        server("ols", "ols", &[], &["ols.json", "main.odin"]),
        server("omnisharp", "OmniSharp", &["--languageserver"], &["*.slnx", "*.sln", "*.csproj"]),
        server("openscad-lsp", "openscad-lsp", &["--stdio"], &[]),
        server("oxfmt-language-server", "oxfmt", &["--lsp"], &[]),
        server("oxlint-language-server", "oxlint", &["--lsp"], &[]),
        server("pasls", "pasls", &[], &[]),
        server("pbkit", "pb", &["lsp"], &[]),
        server("perlnavigator", "perlnavigator", &["--stdio"], &[]),
        server("pest-language-server", "pest-language-server", &[], &[]),
        server("pkl-lsp", "pkl-lsp", &[], &[]),
        ServerConfig {
            settings: json!({
                "defines": [],
                "ponypath": []
            }),
            ..server("pony-lsp", "pony-lsp", &["--stdio"], &["corral.json", "lock.json"])
        },
        ServerConfig {
            settings: json!({
                "prisma": {
                    "enableDiagnostics": true
                }
            }),
            ..server(
                "prisma-language-server",
                "prisma-language-server",
                &["--stdio"],
                &["package.json"],
            )
        },
        server("protols", "protols", &[], &[]),
        server("puppet-languageserver", "puppet-languageserver", &["--stdio"], &[]),
        server(
            "purescript-language-server",
            "purescript-language-server",
            &["--stdio"],
            &["spago.yaml", "spago.dhall", "bower.json"],
        ),
        server(
            "pylsp",
            "pylsp",
            &[],
            &[
                "{uv.lock,poetry.lock}",
                "pyrightconfig.json",
                "pyproject.toml",
                "setup.py",
                "workflow/",
                "Snakefile",
            ],
        ),
        server("pylyzer", "pylyzer", &["--server"], PYTHON),
        server("pyrefly", "pyrefly", &["lsp"], PYTHON),
        ServerConfig {
            settings: json!({}),
            ..server("pyright", "pyright-langserver", &["--stdio"], PYTHON)
        },
        server("pytest-language-server", "pytest-language-server", &[], &[]),
        server("qmlls", "qmlls", &[], &[]),
        server("quint-language-server", "quint-language-server", &["--stdio"], &[]),
        server("r", "R", &["--vanilla", "--no-echo", "-e", "languageserver::run()"], &[]),
        server("racket", "racket", &["-l", "racket-langserver"], &[]),
        server("regols", "regols", &[], &[]),
        server(
            "rescript-language-server",
            "rescript-language-server",
            &["--stdio"],
            &["bsconfig.json"],
        ),
        server("ripple-lsp", "ripple-language-server", &["--stdio"], &["package.json"]),
        server("robotcode", "robotcode", &["language-server", "--stdio"], &[]),
        server("robotframework_ls", "robotframework_ls", &[], &[]),
        server("ron-lsp", "ron-lsp", &[], &["Cargo.lock", "Cargo.toml"]),
        server(
            "roslyn-language-server",
            "roslyn-language-server",
            &["--stdio", "--autoLoadProjects"],
            &["*.slnx", "*.sln", "*.csproj"],
        ),
        server("rshtml-analyzer", "rshtml-analyzer", &["--stdio"], &["Cargo.lock", "Cargo.toml"]),
        server("ruby-lsp", "ruby-lsp", &[], &[]),
        server("ruff", "ruff", &["server"], PYTHON),
        server("rumdl", "rumdl", &["server"], &[".marksman.toml"]),
        server("serve-d", "serve-d", &[], &[]),
        server("slangd", "slangd", &[], &[]),
        server("slint-lsp", "slint-lsp", &[], &[]),
        server("smalisp", "smalisp", &[], &[]),
        server("solargraph", "solargraph", &["stdio"], &[]),
        server("solc", "solc", &["--lsp"], &[]),
        server("sourcekit-lsp", "sourcekit-lsp", &[], &["Package.swift"]),
        server("sourcepawn-studio", "sourcepawn-studio", &[], &[]),
        server("spade-language-server", "swim", &["lsp"], &["swim.toml"]),
        server("starpls", "starpls", &[], &[]),
        server("styx", "styx", &["lsp"], &[]),
        server("superhtml", "superhtml", &["lsp"], &[]),
        ServerConfig {
            settings: json!({
                "configuration": {
                    "typescript": {
                        "inlayHints": {
                            "parameterTypes": {
                                "enabled": true
                            },
                            "variableTypes": {
                                "enabled": true
                            },
                            "propertyDeclarationTypes": {
                                "enabled": true
                            },
                            "functionLikeReturnTypes": {
                                "enabled": true
                            },
                            "enumMemberValues": {
                                "enabled": true
                            },
                            "parameterNames": {
                                "enabled": "all"
                            }
                        }
                    },
                    "javascript": {
                        "inlayHints": {
                            "parameterTypes": {
                                "enabled": true
                            },
                            "variableTypes": {
                                "enabled": true
                            },
                            "propertyDeclarationTypes": {
                                "enabled": true
                            },
                            "functionLikeReturnTypes": {
                                "enabled": true
                            },
                            "enumMemberValues": {
                                "enabled": true
                            },
                            "parameterNames": {
                                "enabled": "all"
                            }
                        }
                    }
                }
            }),
            ..server("svelteserver", "svelteserver", &["--stdio"], &[])
        },
        ServerConfig {
            settings: json!({
                "systemverilog": {
                    "includeIndexing": [
                        "*.{v,vh,sv,svh}",
                        "**/*.{v,vh,sv,svh}"
                    ]
                }
            }),
            ..server("svlangserver", "svlangserver", &[], &[])
        },
        server(
            "swipl",
            "swipl",
            &[
                "-g",
                "use_module(library(lsp_server))",
                "-g",
                "lsp_server:main",
                "-t",
                "halt",
                "--",
                "stdio",
            ],
            &[],
        ),
        server("systemd-lsp", "systemd-lsp", &[], &[]),
        server("tailwindcss-ls", "tailwindcss-language-server", &["--stdio"], &[]),
        ServerConfig { settings: json!({}), ..server("taplo", "taplo", &["lsp", "stdio"], &[]) },
        server("teal-language-server", "teal-language-server", &[], &["tlconfig.lua"]),
        server("templ", "templ", &["lsp"], &["go.work", "go.mod"]),
        server("termux-language-server", "termux-language-server", &[], &[]),
        server("terraform-ls", "terraform-ls", &["serve"], &[]),
        server("texlab", "texlab", &[], &[]),
        server("tilt", "tilt", &["lsp", "start"], &[]),
        server("tinymist", "tinymist", &[], &[]),
        server("tombi", "tombi", &["lsp"], &[]),
        server("ts_query_ls", "ts_query_ls", &[], &[]),
        server("ty", "ty", &["server"], PYTHON),
        ServerConfig {
            settings: json!({
                "hostInfo": "keydo",
                "typescript": {
                    "inlayHints": {
                        "includeInlayEnumMemberValueHints": true,
                        "includeInlayFunctionLikeReturnTypeHints": true,
                        "includeInlayFunctionParameterTypeHints": true,
                        "includeInlayParameterNameHints": "all",
                        "includeInlayParameterNameHintsWhenArgumentMatchesName": true,
                        "includeInlayPropertyDeclarationTypeHints": true,
                        "includeInlayVariableTypeHints": true
                    }
                },
                "javascript": {
                    "inlayHints": {
                        "includeInlayEnumMemberValueHints": true,
                        "includeInlayFunctionLikeReturnTypeHints": true,
                        "includeInlayFunctionParameterTypeHints": true,
                        "includeInlayParameterNameHints": "all",
                        "includeInlayParameterNameHintsWhenArgumentMatchesName": true,
                        "includeInlayPropertyDeclarationTypeHints": true,
                        "includeInlayVariableTypeHints": true
                    }
                }
            }),
            ..server(
                "typescript-language-server",
                "typescript-language-server",
                &["--stdio"],
                JAVASCRIPT,
            )
        },
        server("typespec", "tsp-server", &["--stdio"], &["tspconfig.yaml"]),
        server("vala-language-server", "vala-language-server", &[], &[]),
        server("vale-ls", "vale-ls", &[], &[]),
        server("varlink-language-server", "varlink-language-server", &[], &[]),
        server("verible-verilog-ls", "verible-verilog-ls", &[], &[]),
        server("vhdl_ls", "vhdl_ls", &[], &[]),
        server("vlang-language-server", "v-analyzer", &[], &["v.mod"]),
        ServerConfig {
            settings: json!({
                "provideFormatter": true,
                "css": {
                    "validate": {
                        "enable": true
                    }
                }
            }),
            ..server("vscode-css-language-server", "vscode-css-language-server", &["--stdio"], &[])
        },
        ServerConfig {
            settings: json!({
                "validate": "on",
                "experimental": {
                    "useFlatConfig": false
                },
                "rulesCustomizations": [],
                "run": "onType",
                "problems": {
                    "shortenToSingleLine": false
                },
                "nodePath": "",
                "codeAction": {
                    "disableRuleComment": {
                        "enable": true,
                        "location": "separateLine"
                    },
                    "showDocumentation": {
                        "enable": true
                    }
                },
                "workingDirectory": {
                    "mode": "location"
                }
            }),
            ..server(
                "vscode-eslint-language-server",
                "vscode-eslint-language-server",
                &["--stdio"],
                JAVASCRIPT,
            )
        },
        ServerConfig {
            settings: json!({
                "provideFormatter": true
            }),
            ..server(
                "vscode-html-language-server",
                "vscode-html-language-server",
                &["--stdio"],
                &[],
            )
        },
        ServerConfig {
            settings: json!({
                "provideFormatter": true,
                "json": {
                    "validate": {
                        "enable": true
                    }
                }
            }),
            ..server(
                "vscode-json-language-server",
                "vscode-json-language-server",
                &["--stdio"],
                &[],
            )
        },
        ServerConfig {
            settings: json!({
                "vtsls": {
                    "autoUseWorkspaceTsdk": true
                }
            }),
            ..server("vtsls", "vtsls", &["--stdio"], JAVASCRIPT)
        },
        ServerConfig {
            settings: json!({
                "typescript": {
                    "tsdk": "node_modules/typescript/lib/"
                }
            }),
            ..server("vuels", "vue-language-server", &["--stdio"], JAVASCRIPT)
        },
        server("wasm-language-tools", "wat_server", &[], &[]),
        server("wgsl-analyzer", "wgsl-analyzer", &[], &[]),
        server("wikitext-lsp", "wikitext-lsp", &["--stdio"], &[]),
        server("yaml-language-server", "yaml-language-server", &["--stdio"], &[]),
        server("yamma-server", "yamma-server", &[], &[]),
        server("yls", "yls", &["-vv"], &[]),
        server("zizmor", "zizmor", &["--lsp"], &[]),
        server("zls", "zls", &[], &["build.zig"]),
        server("zuban", "zuban", &["server"], PYTHON),
    ]
}

fn server(name: &str, command: &str, args: &[&str], roots: &[&str]) -> ServerConfig {
    ServerConfig {
        args: args.iter().map(ToString::to_string).collect(),
        roots: roots.iter().map(ToString::to_string).collect(),
        ..ServerConfig::new(name, command)
    }
}

fn rust_analyzer() -> ServerConfig {
    let mut server = ServerConfig::new(RUST_ANALYZER, "rust-analyzer");
    server.roots = vec!["Cargo.lock".into(), "Cargo.toml".into()];
    // It asks for a `rust-analyzer` section too, and keeps these when told there is none.
    server.settings = json!({ "diagnostics": { "experimental": { "enable": true } } });

    // rust-analyzer's own token types and modifiers, over the standard ones.
    let tokens = &mut server.semantic_tokens;
    tokens.draw("typeAlias", "type");
    tokens.draw("union", "type");
    tokens.draw("attribute", "attribute");
    tokens.draw("builtinAttribute", "attribute");
    tokens.draw("derive", "attribute");
    tokens.draw("deriveHelper", "attribute");
    tokens.draw("procMacro", "function.macro");
    tokens.draw("toolModule", "namespace");
    tokens.draw("builtinType", "type.builtin");
    tokens.draw("selfKeyword", "variable.builtin");
    tokens.draw("selfTypeKeyword", "type.builtin");
    tokens.draw("lifetime", "label");
    tokens.draw("const", "constant");
    tokens.draw("constParameter", "constant");
    tokens.draw("static", "constant");
    tokens.draw("boolean", "constant.builtin.boolean");
    tokens.draw("formatSpecifier", "string.special");
    tokens.draw("character", "constant.character");
    tokens.draw("escapeSequence", "constant.character.escape");
    tokens.draw("macroBang", "function.macro");
    tokens.draw("attributeBracket", "attribute");
    // Sent only with rust-analyzer's `semanticHighlighting.operator.specialization` on.
    tokens.draw("arithmetic", "operator");
    tokens.draw("bitwise", "operator");
    tokens.draw("comparison", "operator");
    tokens.draw("logical", "operator");
    tokens.draw("negation", "operator");
    // Sent only with rust-analyzer's `semanticHighlighting.punctuation` on.
    tokens.draw("punctuation", "punctuation");
    tokens.draw("angle", "punctuation.bracket");
    tokens.draw("brace", "punctuation.bracket");
    tokens.draw("bracket", "punctuation.bracket");
    tokens.draw("parenthesis", "punctuation.bracket");
    tokens.draw("colon", "punctuation.delimiter");
    tokens.draw("comma", "punctuation.delimiter");
    tokens.draw("dot", "punctuation.delimiter");
    tokens.draw("semicolon", "punctuation.delimiter");
    // Names rust-analyzer could not resolve or classify; the grammar's guess stands.
    tokens.leave("generic");
    tokens.leave("unresolvedReference");
    tokens.leave("invalidEscapeSequence");
    tokens.refine("keyword.controlFlow", "keyword.control");
    // Code in doc comments; the grammar draws the comment whole.
    tokens.leave("*.injected");
    tokens.leave("keyword.controlFlow.injected");
    server
}

fn lean() -> ServerConfig {
    let mut server = ServerConfig::new(LEAN, "lake");
    server.args = vec!["serve".into()];
    server.roots = vec!["lakefile.lean".into(), "lakefile.toml".into()];
    server.semantic_tokens.draw("leanSorryLike", "keyword.control.exception");
    server
}
