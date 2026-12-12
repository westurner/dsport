//! Parsed build arguments and the `_parse_*` helper functions.
//!
//! All functions are pure (no I/O) so they can be unit-tested without
//! touching the filesystem.

use std::collections::HashMap;
use std::path::PathBuf;

/// Parsed and validated arguments for a `sphinx-build` invocation.
#[derive(Debug, Clone)]
pub struct BuildArgs {
    pub sourcedir: PathBuf,
    pub outputdir: PathBuf,
    pub filenames: Vec<String>,
    pub builder: String,
    pub jobs: usize,
    pub force_all: bool,
    pub freshenv: bool,
    pub doctreedir: PathBuf,
    pub confdir: Option<PathBuf>,
    pub noconfig: bool,
    pub confoverrides: HashMap<String, ConfValue>,
    pub nb_markdown_format: Option<String>,
    pub nb_cell_split: Option<String>,
    pub tags: Vec<String>,
    pub verbosity: u8,
    pub quiet: bool,
    pub really_quiet: bool,
    /// "yes" | "no" | "auto"
    pub color: String,
    pub warnfile: Option<PathBuf>,
    #[cfg(feature = "sqlite-error-db")]
    pub error_db: Option<PathBuf>,
    pub warningiserror: bool,
    pub keep_going: bool,
    pub traceback: bool,
    pub pdb: bool,
    pub exception_on_warning: bool,
    /// When `true`, scan `conf.py` for required packages and exit.
    pub scan_requirements: bool,
    /// When `true`, list available themes without starting a build.
    pub list_themes: bool,
    /// When `true`, list discovered Python plugin entry points without loading them.
    pub list_entry_points: bool,
    /// Explicitly opted-in extension names from `--plugin`.
    pub plugins: Vec<String>,
    /// Print Git-style diffstat for generated output changes.
    pub stat: bool,
    /// Print unified diffs for generated output changes.
    pub diff: bool,
    /// Save generated output diffs to this file.
    pub diff_output: Option<PathBuf>,
}

/// A config override value: either a string or an int (from `-A name=value`
/// where value parses as int).
#[derive(Debug, Clone, PartialEq)]
pub enum ConfValue {
    Str(String),
    Int(i64),
}

impl std::fmt::Display for ConfValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfValue::Str(s) => f.write_str(s),
            ConfValue::Int(i) => write!(f, "{i}"),
        }
    }
}

/// Parse `argv` (excluding the program name) into a [`BuildArgs`].
///
/// Calls the clap parser and then the `_parse_*` helpers.
pub fn parse_args(argv: &[String]) -> Result<BuildArgs, ParseError> {
    let mut full_argv = vec!["sphinx-build".to_owned()];
    full_argv.extend_from_slice(argv);

    let cmd = super::parser::build_parser();
    let m = cmd
        .try_get_matches_from(&full_argv)
        .map_err(|e| ParseError::Clap(e.to_string()))?;

    let sourcedir = m
        .get_one::<String>("sourcedir")
        .map(PathBuf::from)
        .unwrap_or_default();
    let outputdir = m
        .get_one::<String>("outputdir")
        .map(PathBuf::from)
        .unwrap_or_default();
    let filenames: Vec<String> = m
        .get_many::<String>("filenames")
        .unwrap_or_default()
        .cloned()
        .collect();
    let builder = m.get_one::<String>("builder").unwrap().clone();
    let jobs_str = m.get_one::<String>("jobs").unwrap().clone();
    let jobs = jobs_argument(&jobs_str).map_err(ParseError::Validation)?;
    let force_all = m.get_flag("force_all");
    let freshenv = m.get_flag("freshenv");
    let noconfig = m.get_flag("noconfig");

    let doctreedir = parse_doctreedir(
        m.get_one::<String>("doctreedir").map(|s| s.as_str()),
        &outputdir,
    );
    let confdir_raw = m.get_one::<String>("confdir").map(|s| s.as_str());
    let list_themes = m.get_flag("list_themes");
    let list_entry_points = m.get_flag("list_entry_points");
    let metadata_listing = list_themes || list_entry_points;
    let confdir = if metadata_listing
        && sourcedir.as_os_str().is_empty()
        && confdir_raw.is_none()
        && !noconfig
    {
        None
    } else {
        parse_confdir(noconfig, confdir_raw, &sourcedir)
    };

    validate_filenames(force_all, &filenames)?;

    let color = parse_color(m.get_flag("color"), m.get_flag("no_color"));
    let warnfile = m.get_one::<String>("warnfile").map(PathBuf::from);
    #[cfg(feature = "sqlite-error-db")]
    let error_db = m.get_one::<String>("error_db").map(PathBuf::from);

    let define: Vec<String> = m
        .get_many::<String>("define")
        .unwrap_or_default()
        .cloned()
        .collect();
    let htmldefine: Vec<String> = m
        .get_many::<String>("htmldefine")
        .unwrap_or_default()
        .cloned()
        .collect();
    let nitpicky = m.get_flag("nitpicky");
    let confoverrides = parse_confoverrides(&define, &htmldefine, nitpicky)?;

    let tags: Vec<String> = m
        .get_many::<String>("tags")
        .unwrap_or_default()
        .cloned()
        .collect();
    let plugins: Vec<String> = m
        .get_many::<String>("plugins")
        .unwrap_or_default()
        .cloned()
        .collect();
    let verbosity = m.get_count("verbosity");

    Ok(BuildArgs {
        sourcedir,
        outputdir,
        filenames,
        builder,
        jobs,
        force_all,
        freshenv,
        doctreedir,
        confdir,
        noconfig,
        confoverrides,
        nb_markdown_format: m.get_one::<String>("nb_markdown_format").cloned(),
        nb_cell_split: m.get_one::<String>("nb_cell_split").cloned(),
        tags,
        verbosity,
        quiet: m.get_flag("quiet"),
        really_quiet: m.get_flag("really_quiet"),
        color,
        warnfile,
        #[cfg(feature = "sqlite-error-db")]
        error_db,
        warningiserror: m.get_flag("warningiserror"),
        keep_going: m.get_flag("keep_going"),
        traceback: m.get_flag("traceback"),
        pdb: m.get_flag("pdb"),
        exception_on_warning: m.get_flag("exception_on_warning"),
        scan_requirements: m.get_flag("scan_requirements"),
        list_themes,
        list_entry_points,
        plugins,
        stat: m.get_flag("stat"),
        diff: m.get_flag("diff"),
        diff_output: m.get_one::<String>("diff_output").map(PathBuf::from),
    })
}

/// Mirrors `jobs_argument(value)`: `"auto"` → CPU count; positive int → that
/// count; 0 or negative → error.
pub fn jobs_argument(value: &str) -> Result<usize, String> {
    if value == "auto" {
        return Ok(num_cpus::get());
    }
    match value.parse::<i64>() {
        Ok(n) if n > 0 => Ok(n as usize),
        _ => Err("job number should be a positive number".to_owned()),
    }
}

/// Mirrors `_parse_confdir(noconfig, confdir, sourcedir)`.
pub fn parse_confdir(
    noconfig: bool,
    confdir: Option<&str>,
    sourcedir: &std::path::Path,
) -> Option<PathBuf> {
    if noconfig {
        None
    } else if let Some(c) = confdir {
        if c.is_empty() {
            Some(sourcedir.to_path_buf())
        } else {
            Some(PathBuf::from(c))
        }
    } else {
        Some(sourcedir.to_path_buf())
    }
}

/// Mirrors `_parse_doctreedir(doctreedir, outputdir)`.
pub fn parse_doctreedir(doctreedir: Option<&str>, outputdir: &std::path::Path) -> PathBuf {
    match doctreedir {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => outputdir.join(".doctrees"),
    }
}

/// Mirrors `_validate_filenames(parser, force_all, filenames)`.
pub fn validate_filenames(force_all: bool, filenames: &[String]) -> Result<(), ParseError> {
    if force_all && !filenames.is_empty() {
        Err(ParseError::Validation(
            "cannot combine -a option and filenames".to_owned(),
        ))
    } else {
        Ok(())
    }
}

/// Resolve color mode: "yes" | "no" | "auto".
pub fn parse_color(color_flag: bool, no_color_flag: bool) -> String {
    if no_color_flag {
        "no".to_owned()
    } else if color_flag {
        "yes".to_owned()
    } else {
        "auto".to_owned()
    }
}

/// Mirrors `_parse_confoverrides(parser, define, htmldefine, nitpicky)`.
///
/// `-D name=value` → string override.
/// `-A name=value` → int override if `value` parses as int, else string,
///   stored under `html_context.<name>`.
pub fn parse_confoverrides(
    define: &[String],
    htmldefine: &[String],
    nitpicky: bool,
) -> Result<HashMap<String, ConfValue>, ParseError> {
    let mut overrides = HashMap::new();

    for val in define {
        let (key, value) = split_kv(val, "-D")?;
        overrides.insert(key, ConfValue::Str(value));
    }

    for val in htmldefine {
        let (key, value) = split_kv(val, "-A")?;
        let cv = if let Ok(i) = value.parse::<i64>() {
            ConfValue::Int(i)
        } else {
            ConfValue::Str(value)
        };
        overrides.insert(format!("html_context.{key}"), cv);
    }

    if nitpicky {
        overrides.insert("nitpicky".to_owned(), ConfValue::Int(1));
    }

    Ok(overrides)
}

fn split_kv(s: &str, flag: &str) -> Result<(String, String), ParseError> {
    match s.find('=') {
        Some(pos) => Ok((s[..pos].to_owned(), s[pos + 1..].to_owned())),
        None => Err(ParseError::Validation(format!(
            "{flag} option argument must be in the form name=value"
        ))),
    }
}

/// Parse errors.
#[derive(Debug)]
pub enum ParseError {
    Clap(String),
    Validation(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Clap(s) | ParseError::Validation(s) => f.write_str(s),
        }
    }
}
impl std::error::Error for ParseError {}

#[cfg(test)]
mod tests {
    use super::*;

    // ── jobs_argument ──────────────────────────────────────────────────────
    #[test]
    fn jobs_auto_returns_cpu_count() {
        let n = jobs_argument("auto").unwrap();
        assert!(n >= 1);
    }

    #[test]
    fn jobs_positive_int() {
        assert_eq!(jobs_argument("4"), Ok(4));
        assert_eq!(jobs_argument("1"), Ok(1));
    }

    #[test]
    fn jobs_zero_is_error() {
        assert!(jobs_argument("0").is_err());
        let e = jobs_argument("0").unwrap_err();
        assert!(e.contains("positive number"), "got: {e}");
    }

    #[test]
    fn jobs_negative_is_error() {
        assert!(jobs_argument("-1").is_err());
    }

    #[test]
    fn jobs_non_numeric_is_error() {
        assert!(jobs_argument("abc").is_err());
    }

    // ── parse_confdir ──────────────────────────────────────────────────────
    #[test]
    fn confdir_noconfig_returns_none() {
        let src = PathBuf::from("/src");
        assert_eq!(parse_confdir(true, None, &src), None);
    }

    #[test]
    fn confdir_explicit() {
        let src = PathBuf::from("/src");
        assert_eq!(
            parse_confdir(false, Some("/cfg"), &src),
            Some(PathBuf::from("/cfg"))
        );
    }

    #[test]
    fn confdir_empty_value_uses_sourcedir() {
        let src = PathBuf::from("/src");
        assert_eq!(parse_confdir(false, Some(""), &src), Some(src));
    }

    #[test]
    fn confdir_default_is_sourcedir() {
        let src = PathBuf::from("/src");
        assert_eq!(parse_confdir(false, None, &src), Some(src.clone()));
    }

    // ── parse_doctreedir ──────────────────────────────────────────────────
    #[test]
    fn doctreedir_default() {
        let out = PathBuf::from("/out");
        assert_eq!(
            parse_doctreedir(None, &out),
            PathBuf::from("/out/.doctrees")
        );
    }

    #[test]
    fn doctreedir_explicit() {
        let out = PathBuf::from("/out");
        assert_eq!(
            parse_doctreedir(Some("/dtree"), &out),
            PathBuf::from("/dtree")
        );
    }

    // ── validate_filenames ────────────────────────────────────────────────
    #[test]
    fn filenames_no_conflict() {
        assert!(validate_filenames(false, &["file.rst".to_owned()]).is_ok());
        assert!(validate_filenames(true, &[]).is_ok());
    }

    #[test]
    fn filenames_force_all_with_files_errors() {
        let e = validate_filenames(true, &["f.rst".to_owned()]).unwrap_err();
        assert!(e.to_string().contains("cannot combine"), "got: {e}");
    }

    // ── parse_confoverrides ───────────────────────────────────────────────
    #[test]
    fn define_key_value() {
        let ovr = parse_confoverrides(&["language=fr".to_owned()], &[], false).unwrap();
        assert_eq!(ovr.get("language"), Some(&ConfValue::Str("fr".to_owned())));
    }

    #[test]
    fn htmldefine_int() {
        let ovr = parse_confoverrides(&[], &["myvar=42".to_owned()], false).unwrap();
        assert_eq!(ovr.get("html_context.myvar"), Some(&ConfValue::Int(42)));
    }

    #[test]
    fn htmldefine_string() {
        let ovr = parse_confoverrides(&[], &["title=Foo Bar".to_owned()], false).unwrap();
        assert_eq!(
            ovr.get("html_context.title"),
            Some(&ConfValue::Str("Foo Bar".to_owned()))
        );
    }

    #[test]
    fn conf_value_display_formats_string_and_int() {
        assert_eq!(ConfValue::Str("value".into()).to_string(), "value");
        assert_eq!(ConfValue::Int(42).to_string(), "42");
    }

    #[test]
    fn nitpicky_sets_override() {
        let ovr = parse_confoverrides(&[], &[], true).unwrap();
        assert_eq!(ovr.get("nitpicky"), Some(&ConfValue::Int(1)));
    }

    #[test]
    fn define_missing_equals_errors() {
        let r = parse_confoverrides(&["noeqsign".to_owned()], &[], false);
        assert!(r.is_err());
        assert!(r.unwrap_err().to_string().contains("name=value"));
    }

    // ── parse_color ───────────────────────────────────────────────────────
    #[test]
    fn color_auto_by_default() {
        assert_eq!(parse_color(false, false), "auto");
    }

    #[test]
    fn color_no() {
        assert_eq!(parse_color(false, true), "no");
    }

    #[test]
    fn color_yes() {
        assert_eq!(parse_color(true, false), "yes");
    }

    #[test]
    fn diff_flags_default_off_and_accept_output_path() {
        let defaults = parse_args(&["docs".into(), "_build".into()]).unwrap();
        assert!(!defaults.stat);
        assert!(!defaults.diff);
        assert_eq!(defaults.diff_output, None);

        let parsed = parse_args(&[
            "docs".into(),
            "_build".into(),
            "--stat".into(),
            "--diff".into(),
            "--diff-output=changes.diff".into(),
        ])
        .unwrap();
        assert!(parsed.stat);
        assert!(parsed.diff);
        assert_eq!(parsed.diff_output, Some(PathBuf::from("changes.diff")));
    }

    #[test]
    fn list_themes_does_not_require_build_paths_or_implicitly_select_cwd_config() {
        let parsed = parse_args(&["--list-themes".into()]).unwrap();
        assert!(parsed.list_themes);
        assert!(!parsed.list_entry_points);
        assert!(parsed.sourcedir.as_os_str().is_empty());
        assert!(parsed.outputdir.as_os_str().is_empty());
        assert_eq!(parsed.confdir, None);

        let explicit = parse_args(&["--list-themes".into(), "-c".into(), "docs".into()]).unwrap();
        assert_eq!(explicit.confdir, Some(PathBuf::from("docs")));

        let with_source = parse_args(&["--list-themes".into(), "docs".into()]).unwrap();
        assert_eq!(with_source.confdir, Some(PathBuf::from("docs")));

        let no_conf = parse_args(&["--list-themes".into(), "-C".into()]).unwrap();
        assert_eq!(no_conf.confdir, None);
    }

    #[test]
    fn list_entry_points_does_not_require_build_paths_or_load_cwd_config() {
        let parsed = parse_args(&["--list-entry-points".into()]).unwrap();
        assert!(!parsed.list_themes);
        assert!(parsed.list_entry_points);
        assert!(parsed.sourcedir.as_os_str().is_empty());
        assert!(parsed.outputdir.as_os_str().is_empty());
        assert_eq!(parsed.confdir, None);

        let both = parse_args(&["--list-themes".into(), "--list-entry-points".into()]).unwrap();
        assert!(both.list_themes);
        assert!(both.list_entry_points);
        assert_eq!(both.confdir, None);
    }

    #[test]
    fn plugin_flags_are_repeatable_explicit_opt_ins() {
        let parsed = parse_args(&[
            "--plugin".into(),
            "first.extension".into(),
            "--plugin=second.extension".into(),
            "src".into(),
            "out".into(),
        ])
        .unwrap();
        assert_eq!(parsed.plugins, vec!["first.extension", "second.extension"]);
    }

    #[test]
    fn notebook_flags_are_parsed_for_config_overrides() {
        let parsed = parse_args(&[
            "--nb-markdown-format".into(),
            "txt".into(),
            "--nb-cell-split".into(),
            "m1".into(),
            "docs".into(),
            "build".into(),
        ])
        .unwrap();
        assert_eq!(parsed.nb_markdown_format.as_deref(), Some("txt"));
        assert_eq!(parsed.nb_cell_split.as_deref(), Some("m1"));
    }

    #[test]
    fn parse_args_covers_command_line_and_console_flags() {
        let argv = [
            "-b",
            "dirhtml",
            "-j",
            "auto",
            "-E",
            "-d",
            "/tmp/doctrees",
            "-c",
            "/tmp/conf",
            "-C",
            "-D",
            "language=fr",
            "-A",
            "count=42",
            "-t",
            "draft",
            "-n",
            "-v",
            "-v",
            "-q",
            "-Q",
            "-N",
            "-w",
            "/tmp/warnings.txt",
            "-W",
            "--keep-going",
            "-T",
            "-P",
            "--exception-on-warning",
            "--scan-requirements",
            "src",
            "out",
            "guide/index.rst",
        ]
        .into_iter()
        .map(String::from)
        .collect::<Vec<_>>();

        let parsed = parse_args(&argv).unwrap();
        assert_eq!(parsed.builder, "dirhtml");
        assert_eq!(parsed.jobs, num_cpus::get());
        assert!(!parsed.force_all);
        assert!(parsed.freshenv);
        assert_eq!(parsed.doctreedir, PathBuf::from("/tmp/doctrees"));
        assert_eq!(parsed.confdir, None);
        assert!(parsed.noconfig);
        assert_eq!(parsed.tags, vec!["draft"]);
        assert_eq!(parsed.verbosity, 2);
        assert!(parsed.quiet);
        assert!(parsed.really_quiet);
        assert_eq!(parsed.color, "no");
        assert_eq!(parsed.warnfile, Some(PathBuf::from("/tmp/warnings.txt")));
        assert!(parsed.warningiserror);
        assert!(parsed.keep_going);
        assert!(parsed.traceback);
        assert!(parsed.pdb);
        assert!(parsed.exception_on_warning);
        assert!(parsed.scan_requirements);
        assert_eq!(parsed.filenames, vec!["guide/index.rst"]);
        assert_eq!(
            parsed.confoverrides["language"],
            ConfValue::Str("fr".into())
        );
        assert_eq!(
            parsed.confoverrides["html_context.count"],
            ConfValue::Int(42)
        );

        let force_args = vec!["-a".to_owned(), "src".to_owned(), "out".to_owned()];
        assert!(parse_args(&force_args).unwrap().force_all);

        let explicit_conf = vec![
            "-c".to_owned(),
            "/tmp/conf".to_owned(),
            "src".to_owned(),
            "out".to_owned(),
        ];
        assert_eq!(
            parse_args(&explicit_conf).unwrap().confdir,
            Some(PathBuf::from("/tmp/conf"))
        );
    }

    #[test]
    fn parse_args_rejects_missing_required_positionals_and_conflicting_colors() {
        let missing_output = vec!["src".to_owned()];
        assert!(matches!(
            parse_args(&missing_output),
            Err(ParseError::Clap(_))
        ));

        let conflicting = vec![
            "--color".to_owned(),
            "--no-color".to_owned(),
            "src".to_owned(),
            "out".to_owned(),
        ];
        assert!(matches!(parse_args(&conflicting), Err(ParseError::Clap(_))));

        // Empty -d falls back to outputdir/.doctrees.
        let empty_doctree =
            parse_args(&["-d".into(), "".into(), "src".into(), "out".into()]).unwrap();
        assert_eq!(empty_doctree.doctreedir, PathBuf::from("out/.doctrees"));
    }
}
