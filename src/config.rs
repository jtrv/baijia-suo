#![forbid(unsafe_code)]

//! Configuration for baijia-suo.
//!
//! Configuration comes from two places, merged in [`Config::from_args`]:
//!
//! 1. A TOML config file, loaded from `-C <path>` if given, else
//!    `$XDG_CONFIG_HOME/baijia-suo/config.toml` (default
//!    `~/.config/baijia-suo/config.toml`), else `/etc/baijia-suo/config.toml`.
//! 2. CLI flags, which override file values.
//!
//! Schema (all keys optional):
//!
//! ```toml
//! color = "1a2b3c"          # background, RRGGBB(AA)
//! animation = ["ripple"]    # one mode, a list to cycle, or "random"
//! cycle = 60                # seconds per mode when cycling
//! daemonize = false
//!
//! [indicator]
//! mode = "fade"
//! opacity = 1.0
//! color = "3c3c3c"
//! ```
//!
//! Values feed the same validation as the CLI flags of the same name.
//! Unknown keys are rejected by name.

use crate::animation::AnimConfig;
use crate::args::Args;
use std::path::PathBuf;
use std::time::Duration;

const MAX_CYCLE_SECS: u64 = 365 * 24 * 60 * 60;

/// Color represented as RGBA components (0.0 - 1.0).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Default for Color {
    /// Opaque black.
    fn default() -> Self {
        Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        }
    }
}

impl Color {
    /// Parse a color from hex string (RRGGBB or RRGGBBAA format).
    pub fn from_hex(s: &str) -> Result<Self, String> {
        let s = s.trim_start_matches('#');
        let hex = u32::from_str_radix(s, 16).map_err(|_| format!("invalid hex color: {}", s))?;

        match s.len() {
            6 => Ok(Color {
                r: ((hex >> 16) & 0xFF) as f64 / 255.0,
                g: ((hex >> 8) & 0xFF) as f64 / 255.0,
                b: (hex & 0xFF) as f64 / 255.0,
                a: 1.0,
            }),
            8 => Ok(Color {
                r: ((hex >> 24) & 0xFF) as f64 / 255.0,
                g: ((hex >> 16) & 0xFF) as f64 / 255.0,
                b: ((hex >> 8) & 0xFF) as f64 / 255.0,
                a: (hex & 0xFF) as f64 / 255.0,
            }),
            _ => Err(format!("invalid color format: {}", s)),
        }
    }
}

/// Animation configuration.
#[derive(Debug, Clone)]
pub struct AnimationConfig {
    /// Animation modes to play. Empty means a solid background; more than one
    /// is cycled through (shuffled) with `cycle` airtime each.
    pub modes: Vec<String>,
    /// How long each mode plays before cycling to the next.
    pub cycle: Duration,
    /// Animation parameters.
    pub params: AnimConfig,
}

impl Default for AnimationConfig {
    fn default() -> Self {
        AnimationConfig {
            modes: Vec::new(),
            cycle: Duration::from_secs(60),
            // count/size/delay_us of 0 mean "use the mode's own default"
            // (see e.g. modes::worm::new), matching xscreensaver behavior.
            // width/height are placeholders; the player resizes to the
            // real output dimensions on the first frame.
            params: AnimConfig {
                width: 1920,
                height: 1080,
                count: 0,
                cycles: 0,
                size: 0,
                ncolors: 64,
                delay_us: 0,
                max_fps: 0,
            },
        }
    }
}

/// Indicator configuration.
#[derive(Debug, Clone)]
pub struct IndicatorConfig {
    /// Position X (0.0 = left, 1.0 = right, 0.5 = center).
    pub x_position: f64,
    /// Position Y (0.0 = top, 1.0 = bottom, 0.5 = center).
    pub y_position: f64,
    /// Radius of the indicator ring.
    pub radius: f64,
    /// Which typing-indicator animation to draw.
    pub mode: crate::render::indicator::IndicatorMode,
    /// Overall opacity of the indicator chrome (the inner disk), 0.0-1.0.
    pub opacity: f64,
    /// Override for the idle/typing disk color. Semantic state colors
    /// (success green, invalid red, caps amber) are unaffected.
    pub color: Option<Color>,
}

impl Default for IndicatorConfig {
    fn default() -> Self {
        IndicatorConfig {
            x_position: 0.5,
            y_position: 0.5,
            radius: 100.0,
            mode: crate::render::indicator::IndicatorMode::default(),
            opacity: 1.0,
            color: None,
        }
    }
}

/// Main configuration for baijia-suo.
#[derive(Debug, Clone, Default)]
pub struct Config {
    /// Suspend animations (solid background) when the battery is
    /// discharging at/below this percent. 0 = disabled.
    pub low_battery_percent: u32,
    /// Background color.
    pub background_color: Color,
    /// Animation configuration.
    pub animation: AnimationConfig,
    /// Indicator configuration.
    pub indicator: IndicatorConfig,
    /// Daemonize mode.
    pub daemonize: bool,
    /// Log per-frame timing aggregates (CLI-only debug flag).
    pub debug_timing: bool,
    /// Readiness file descriptor.
    pub ready_fd: Option<i32>,
}

/// Options read from the TOML config. Unknown keys (top-level or in
/// `[indicator]`) are rejected by name, keeping the accepted surface small and
/// auditable. Values are validated the same way as the matching CLI flag in
/// [`Config::build`].
#[derive(Debug, Default)]
struct FileConfig {
    color: Option<String>,
    /// A single mode (`animation = "spiral"`) or a list
    /// (`animation = ["spiral", "flame"]`).
    animation: Option<Vec<String>>,
    /// Seconds each mode plays before cycling (with multiple modes).
    cycle: Option<u64>,
    /// Frame-rate cap for animations; unset = uncapped (each mode's own clock).
    max_fps: Option<u32>,
    /// Suspend animations below this battery percent; unset = never.
    low_battery_percent: Option<u32>,
    daemonize: Option<bool>,
    indicator: IndicatorFile,
}

#[derive(Debug, Default)]
struct IndicatorFile {
    mode: Option<String>,
    /// A TOML float, e.g. `opacity = 0.85`; range-checked in `build`.
    opacity: Option<f64>,
    color: Option<String>,
}

#[derive(Debug)]
enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Array(Vec<Value>),
}

impl Value {
    fn string(self, key: &str) -> Result<String, String> {
        match self {
            Value::Str(s) => Ok(s),
            _ => Err(format!("`{key}` must be a string")),
        }
    }

    fn int<T: TryFrom<i64>>(self, key: &str) -> Result<T, String> {
        match self {
            Value::Int(n) => T::try_from(n).map_err(|_| format!("`{key}` is out of range")),
            _ => Err(format!("`{key}` must be an integer")),
        }
    }
}

fn set<T>(slot: &mut Option<T>, key: &str, value: T) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("duplicate key `{key}`"));
    }
    Ok(())
}

impl FileConfig {
    /// Parses the subset of TOML this schema can use: comments, the
    /// `[indicator]` table, and `key = value` with basic or literal strings,
    /// integers, floats, booleans and (multi-line) arrays. Anything else is
    /// an error, which `from_args` turns into the degraded configuration.
    fn parse(text: &str) -> Result<Self, String> {
        let mut parser = TomlParser { text, pos: 0 };
        let mut file = FileConfig::default();
        parser
            .document(&mut file)
            .map_err(|e| format!("invalid config: line {}: {e}", parser.line()))?;
        Ok(file)
    }

    fn set(&mut self, in_indicator: bool, key: &str, value: Value) -> Result<(), String> {
        match (in_indicator, key) {
            (false, "color") => set(&mut self.color, key, value.string(key)?),
            (false, "animation") => {
                let modes = match value {
                    Value::Str(s) => vec![s],
                    Value::Array(items) => items
                        .into_iter()
                        .map(|item| item.string(key))
                        .collect::<Result<_, _>>()?,
                    _ => return Err(format!("`{key}` must be a mode name or a list of them")),
                };
                set(&mut self.animation, key, modes)
            }
            (false, "cycle") => set(&mut self.cycle, key, value.int(key)?),
            (false, "max_fps") => set(&mut self.max_fps, key, value.int(key)?),
            (false, "low_battery_percent") => {
                set(&mut self.low_battery_percent, key, value.int(key)?)
            }
            (false, "daemonize") => match value {
                Value::Bool(b) => set(&mut self.daemonize, key, b),
                _ => Err(format!("`{key}` must be true or false")),
            },
            (true, "mode") => set(&mut self.indicator.mode, key, value.string(key)?),
            (true, "color") => set(&mut self.indicator.color, key, value.string(key)?),
            (true, "opacity") => {
                let opacity = match value {
                    Value::Float(f) => f,
                    Value::Int(n) => n as f64,
                    _ => return Err(format!("`{key}` must be a number")),
                };
                set(&mut self.indicator.opacity, key, opacity)
            }
            (false, _) => Err(format!("unknown key `{key}`")),
            (true, _) => Err(format!("unknown key `{key}` in [indicator]")),
        }
    }
}

struct TomlParser<'a> {
    text: &'a str,
    pos: usize,
}

impl<'a> TomlParser<'a> {
    fn line(&self) -> usize {
        self.text[..self.pos].matches('\n').count() + 1
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn eat(&mut self, c: char) -> bool {
        let found = self.peek() == Some(c);
        if found {
            self.pos += c.len_utf8();
        }
        found
    }

    /// Spaces and tabs, then an optional comment.
    fn skip_inline(&mut self) {
        while self.eat(' ') || self.eat('\t') {}
        if self.peek() == Some('#') {
            let end = self.rest().find('\n').unwrap_or(self.rest().len());
            self.pos += end;
        }
    }

    /// Blank lines, comments and line breaks.
    fn skip_blank(&mut self) {
        loop {
            self.skip_inline();
            if !(self.eat('\n') || self.rest().starts_with("\r\n") && self.eat('\r')) {
                return;
            }
        }
    }

    fn end_of_line(&mut self) -> Result<(), String> {
        self.skip_inline();
        if self.peek().is_none() || self.eat('\n') || self.rest().starts_with("\r\n") {
            Ok(())
        } else {
            Err("expected end of line".into())
        }
    }

    fn key(&mut self) -> Result<&'a str, String> {
        let len = self
            .rest()
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
            .unwrap_or(self.rest().len());
        if len == 0 {
            return Err("expected a key".into());
        }
        let key = &self.rest()[..len];
        self.pos += len;
        Ok(key)
    }

    fn document(&mut self, file: &mut FileConfig) -> Result<(), String> {
        let mut in_indicator = false;
        loop {
            self.skip_blank();
            if self.peek().is_none() {
                return Ok(());
            }
            if self.eat('[') {
                self.skip_inline();
                let table = self.key()?;
                self.skip_inline();
                if table != "indicator" || !self.eat(']') {
                    return Err(format!("unknown table `{table}`"));
                }
                if in_indicator {
                    return Err("duplicate table `indicator`".into());
                }
                in_indicator = true;
            } else {
                let key = self.key()?;
                self.skip_inline();
                if !self.eat('=') {
                    return Err(format!("expected `=` after `{key}`"));
                }
                self.skip_inline();
                let value = self.value()?;
                file.set(in_indicator, key, value)?;
            }
            self.end_of_line()?;
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        match self.peek() {
            Some('"') if self.rest().starts_with("\"\"\"") => {
                Err("multi-line strings are not supported".into())
            }
            Some('"') => self.basic_string().map(Value::Str),
            Some('\'') if self.rest().starts_with("'''") => {
                Err("multi-line strings are not supported".into())
            }
            Some('\'') => {
                self.bump();
                let end = self
                    .rest()
                    .find(['\'', '\n'])
                    .ok_or("unterminated string")?;
                if !self.rest()[end..].starts_with('\'') {
                    return Err("unterminated string".into());
                }
                let s = self.rest()[..end].to_owned();
                self.pos += end + 1;
                Ok(Value::Str(s))
            }
            Some('[') => {
                self.bump();
                let mut items = Vec::new();
                loop {
                    self.skip_blank();
                    if self.eat(']') {
                        return Ok(Value::Array(items));
                    }
                    items.push(self.value()?);
                    self.skip_blank();
                    if !self.eat(',') {
                        self.skip_blank();
                        if self.eat(']') {
                            return Ok(Value::Array(items));
                        }
                        return Err("expected `,` or `]` in array".into());
                    }
                }
            }
            _ => {
                let len = self
                    .rest()
                    .find(|c: char| !(c.is_ascii_alphanumeric() || "+-._".contains(c)))
                    .unwrap_or(self.rest().len());
                let token = &self.text[self.pos..self.pos + len];
                self.pos += len;
                let digits = token.replace('_', "");
                match token {
                    "true" => Ok(Value::Bool(true)),
                    "false" => Ok(Value::Bool(false)),
                    _ if digits.contains(['.', 'e', 'E'])
                        || matches!(digits.trim_start_matches(['+', '-']), "inf" | "nan") =>
                    {
                        digits
                            .parse()
                            .map(Value::Float)
                            .map_err(|_| format!("invalid value `{token}`"))
                    }
                    _ => digits
                        .parse()
                        .map(Value::Int)
                        .map_err(|_| format!("invalid value `{token}`")),
                }
            }
        }
    }

    fn basic_string(&mut self) -> Result<String, String> {
        self.bump();
        let mut out = String::new();
        loop {
            match self.bump().ok_or("unterminated string")? {
                '"' => return Ok(out),
                '\\' => {
                    let escaped = match self.bump().ok_or("unterminated string")? {
                        'b' => '\u{8}',
                        't' => '\t',
                        'n' => '\n',
                        'f' => '\u{c}',
                        'r' => '\r',
                        '"' => '"',
                        '\\' => '\\',
                        u @ ('u' | 'U') => {
                            let len = if u == 'u' { 4 } else { 8 };
                            let hex = self.rest().get(..len).ok_or("invalid escape")?;
                            self.pos += len;
                            u32::from_str_radix(hex, 16)
                                .ok()
                                .and_then(char::from_u32)
                                .ok_or("invalid escape")?
                        }
                        _ => return Err("invalid escape".into()),
                    };
                    out.push(escaped);
                }
                '\n' => return Err("unterminated string".into()),
                c => out.push(c),
            }
        }
    }
}

/// First existing default config file:
/// `$XDG_CONFIG_HOME/baijia-suo/config.toml`, else
/// `~/.config/baijia-suo/config.toml`, else `/etc/baijia-suo/config.toml`.
fn default_config_path() -> Option<PathBuf> {
    let user_base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")));
    if let Some(base) = user_base {
        let path = base.join("baijia-suo/config.toml");
        if path.exists() {
            return Some(path);
        }
    }
    let etc = PathBuf::from("/etc/baijia-suo/config.toml");
    etc.exists().then_some(etc)
}

impl Config {
    /// Build the runtime configuration: load the config file (explicit `-C`
    /// path, else the first existing default location), then apply CLI
    /// flags on top. CLI flags override file values.
    pub(crate) fn from_args(args: &Args) -> Result<Self, String> {
        let path = args
            .config
            .clone()
            .map(PathBuf::from)
            .or_else(default_config_path);
        let Some(path) = path else {
            return Self::build(args, FileConfig::default());
        };

        let file = match std::fs::read_to_string(&path) {
            Ok(text) => match FileConfig::parse(&text) {
                Ok(file) => file,
                Err(error) => {
                    log::warn!(
                        "cannot parse config file {}: {}; using degraded visual configuration",
                        path.display(),
                        error
                    );
                    return Self::build(args, FileConfig::default());
                }
            },
            Err(error) => {
                log::warn!(
                    "cannot read config file {}: {}; using degraded visual configuration",
                    path.display(),
                    error
                );
                return Self::build(args, FileConfig::default());
            }
        };

        match Self::build(args, file) {
            Ok(config) => Ok(config),
            Err(error) => match Self::build(args, FileConfig::default()) {
                Ok(config) => {
                    // Opaque black keeps OLED pixels off while the indicator remains usable.
                    log::warn!(
                        "invalid config file {}: {}; using degraded visual configuration",
                        path.display(),
                        error
                    );
                    Ok(config)
                }
                Err(cli_error) => Err(cli_error),
            },
        }
    }

    /// Merge CLI arguments over file options and validate the result.
    fn build(args: &Args, file: FileConfig) -> Result<Self, String> {
        fn pick(cli: &Option<String>, file: Option<String>) -> Option<String> {
            cli.clone().or(file)
        }

        let mut indicator = IndicatorConfig::default();
        if let Some(m) = pick(&args.indicator_mode, file.indicator.mode) {
            indicator.mode = m.parse()?;
        }
        // Opacity comes as a string from the CLI, an f64 from the file; the CLI
        // wins. Validate the resolved value against the same range either way.
        let opacity = match &args.indicator_opacity {
            Some(s) => Some(s.parse::<f64>().map_err(|_| {
                format!("invalid indicator opacity: '{s}' (expected a number in 0.0-1.0)")
            })?),
            None => file.indicator.opacity,
        };
        if let Some(v) = opacity {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!(
                    "indicator opacity out of range: {v} (expected 0.0-1.0)"
                ));
            }
            indicator.opacity = v;
        }
        if let Some(c) = pick(&args.indicator_color, file.indicator.color) {
            indicator.color = Some(Color::from_hex(&c)?);
        }

        let cycle_secs = args.cycle.or(file.cycle).unwrap_or(60).max(1);
        if cycle_secs > MAX_CYCLE_SECS {
            return Err(format!(
                "animation cycle {cycle_secs}s exceeds maximum {MAX_CYCLE_SECS}s"
            ));
        }

        Ok(Config {
            // 0 = disabled.
            low_battery_percent: args
                .low_battery_percent
                .or(file.low_battery_percent)
                .unwrap_or(0),
            // --no-daemonize is the only way to express "explicitly off": a
            // config file's `daemonize = true` would otherwise win
            // unconditionally, and detaching is what breaks supervisors that
            // track the locker by child lifetime.
            daemonize: !args.no_daemonize && (args.daemonize || file.daemonize.unwrap_or(false)),
            debug_timing: args.debug_timing,
            ready_fd: args.ready_fd,
            background_color: pick(&args.color, file.color)
                .map(|c| Color::from_hex(&c))
                .transpose()?
                .unwrap_or_default(),
            animation: AnimationConfig {
                // CLI list wins if given, else the file's, else none.
                modes: expand_modes(if args.animation.is_empty() {
                    file.animation.unwrap_or_default()
                } else {
                    args.animation.clone()
                }),
                // At least 1 s, so cycling can't switch every frame.
                cycle: Duration::from_secs(cycle_secs),
                params: AnimConfig {
                    // 0 = uncapped, the original per-mode clocks.
                    max_fps: args.max_fps.or(file.max_fps).unwrap_or(0),
                    ..AnimationConfig::default().params
                },
            },
            indicator,
        })
    }
}

/// Expand the `random`/`all` keyword (used alone) to every registered mode.
/// Any other list is returned as-is; `Playlist` validates and shuffles it.
fn expand_modes(list: Vec<String>) -> Vec<String> {
    if list.len() == 1 && matches!(list[0].to_ascii_lowercase().as_str(), "random" | "all") {
        let mut all = crate::animation::AnimRegistry::new().available_modes();
        all.sort();
        all
    } else {
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(argv: &[&str]) -> Args {
        Args::parse_from(std::iter::once("baijia-suo").chain(argv.iter().copied()))
    }

    fn from_cli(argv: &[&str]) -> Result<Config, String> {
        Config::build(&args(argv), FileConfig::default())
    }

    #[test]
    fn color_from_hex_rgb() {
        let c = Color::from_hex("#FF0000").unwrap();
        assert_eq!(c.r, 1.0);
        assert_eq!(c.g, 0.0);
        assert_eq!(c.b, 0.0);
        assert_eq!(c.a, 1.0);
    }

    #[test]
    fn color_from_hex_rgba() {
        let c = Color::from_hex("#FF000080").unwrap();
        assert_eq!(c.r, 1.0);
        assert_eq!(c.g, 0.0);
        assert_eq!(c.b, 0.0);
        assert!((c.a - 128.0 / 255.0).abs() < 0.01);
    }

    #[test]
    fn color_from_hex_shorthand() {
        let c = Color::from_hex("FFFFFF").unwrap();
        assert_eq!(c.r, 1.0);
        assert_eq!(c.g, 1.0);
        assert_eq!(c.b, 1.0);
    }

    #[test]
    fn color_invalid_hex() {
        assert!(Color::from_hex("notacolor").is_err());
        assert!(Color::from_hex("#GGG").is_err());
    }

    #[test]
    fn background_defaults_to_opaque_black() {
        let cfg = from_cli(&[]).unwrap();
        assert_eq!(
            cfg.background_color,
            Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0
            }
        );
        assert!(!cfg.daemonize);
    }

    #[test]
    fn indicator_opacity_validated() {
        // File path: a TOML float, range-checked in `build`.
        let file = |toml: &str| Config::build(&args(&[]), FileConfig::parse(toml).unwrap());
        assert_eq!(
            file("[indicator]\nopacity = 0.8")
                .unwrap()
                .indicator
                .opacity,
            0.8
        );
        assert!(file("[indicator]\nopacity = 1.5").is_err());
        assert!(file("[indicator]\nopacity = -0.1").is_err());
        assert!(file("[indicator]\nopacity = nan").is_err());

        // CLI path: a string, parsed then range-checked (shares the range).
        let cli = |s: &str| from_cli(&["--indicator-opacity", s]);
        assert_eq!(cli("1.0").unwrap().indicator.opacity, 1.0);
        assert!(cli("1.5").is_err());
        assert!(cli("garbage").is_err());

        // default is fully opaque
        let cfg = from_cli(&[]).unwrap();
        assert_eq!(cfg.indicator.opacity, 1.0);
        assert_eq!(cfg.indicator.color, None);
    }

    #[test]
    fn indicator_color_from_args() {
        let cfg = from_cli(&["--indicator-color", "FF8800"]).unwrap();
        let c = cfg.indicator.color.unwrap();
        assert_eq!(c.r, 1.0);
        assert!((c.g - 136.0 / 255.0).abs() < 0.01);
        assert_eq!(c.b, 0.0);
        assert!(from_cli(&["--indicator-color", "nothex"]).is_err());
    }

    #[test]
    fn anim_params_default_to_mode_defaults() {
        // 0 = "use the mode's own default"; the same params must come out
        // of both Default and the CLI path (F8: one source of truth).
        let d = AnimationConfig::default().params;
        let cfg = from_cli(&["--animation", "worm"]).unwrap();
        assert_eq!(cfg.animation.modes, vec!["worm".to_string()]);
        assert_eq!(cfg.animation.params.count, 0);
        assert_eq!(cfg.animation.params.size, 0);
        assert_eq!(cfg.animation.params.count, d.count);
        assert_eq!(cfg.animation.params.size, d.size);
    }

    #[test]
    fn file_parse_happy_path() {
        let f = FileConfig::parse(
            "# a comment\n\
             color = \"1a2b3c\"\n\
             animation = \"spiral\"\n\
             daemonize = true\n\
             \n\
             [indicator]\n\
             mode = \"dots\"\n\
             opacity = 0.5\n\
             color = \"ff8800\"\n",
        )
        .unwrap();
        assert_eq!(f.color.as_deref(), Some("1a2b3c"));
        assert_eq!(f.animation, Some(vec!["spiral".to_string()]));
        assert_eq!(f.indicator.mode.as_deref(), Some("dots"));
        assert_eq!(f.indicator.opacity, Some(0.5));
        assert_eq!(f.indicator.color.as_deref(), Some("ff8800"));
        assert_eq!(f.daemonize, Some(true));
    }

    #[test]
    fn file_parse_comments_and_empty() {
        let f = FileConfig::parse("# just comments\n\n").unwrap();
        assert!(f.color.is_none());
        assert_eq!(f.daemonize, None);
    }

    #[test]
    fn file_parse_unknown_key_named() {
        let err =
            FileConfig::parse("color = \"000000\"\nbackground-image = \"/x.png\"\n").unwrap_err();
        assert!(
            err.contains("background-image"),
            "error should name the key: {err}"
        );
        let nested = FileConfig::parse("[indicator]\nsize = 5\n").unwrap_err();
        assert!(
            nested.contains("size"),
            "should name the nested key: {nested}"
        );
    }

    #[test]
    fn file_parse_wrong_type_rejected() {
        assert!(FileConfig::parse("color = 5\n").is_err());
        assert!(FileConfig::parse("daemonize = \"yes\"\n").is_err());
        assert!(FileConfig::parse("[indicator]\nopacity = \"high\"\n").is_err());
        assert!(FileConfig::parse("not valid toml =").is_err());
        assert!(FileConfig::parse("cycle = -1\n").is_err());
    }

    #[test]
    fn file_parse_toml_forms() {
        let f = FileConfig::parse(
            "color = '1a2b3c'  # trailing comment\r\n\
             animation = [\n  \"spi\\u0072al\",  # first\n  'flame',\n]\n\
             cycle = 1_000\n\
             [ indicator ]\n\
             opacity = 1\n",
        )
        .unwrap();
        assert_eq!(f.color.as_deref(), Some("1a2b3c"));
        assert_eq!(f.animation, Some(vec!["spiral".into(), "flame".into()]));
        assert_eq!(f.cycle, Some(1000));
        assert_eq!(f.indicator.opacity, Some(1.0));
    }

    #[test]
    fn file_parse_rejects_what_toml_rejects() {
        let dup = FileConfig::parse("\ncolor = \"a\"\ncolor = \"b\"\n").unwrap_err();
        assert!(dup.contains("line 3") && dup.contains("duplicate"), "{dup}");
        assert!(FileConfig::parse("[indicator]\n[indicator]\n").is_err());
        assert!(FileConfig::parse("[other]\n").is_err());
        assert!(FileConfig::parse("color = \"a\" daemonize = true\n").is_err());
        assert!(FileConfig::parse("color = \"unterminated\n").is_err());
        assert!(FileConfig::parse("animation = [\"a\" \"b\"]\n").is_err());
        assert!(FileConfig::parse("indicator.mode = \"fade\"\n").is_err());
    }

    #[test]
    fn cli_overrides_file() {
        let file =
            FileConfig::parse("color = \"ff0000\"\nanimation = \"spiral\"\ndaemonize = true\n")
                .unwrap();
        let cfg = Config::build(&args(&["--color", "00ff00"]), file).unwrap();
        // CLI wins where given...
        assert_eq!(cfg.background_color, Color::from_hex("00ff00").unwrap());
        // ...file value survives where the CLI is silent.
        assert_eq!(cfg.animation.modes, vec!["spiral".to_string()]);
        assert!(cfg.daemonize);
    }

    #[test]
    fn no_daemonize_overrides_file_and_flag() {
        let on = || FileConfig::parse("daemonize = true\n").unwrap();

        // The gap this closes: without --no-daemonize a file's `true` wins
        // unconditionally, so a supervisor cannot opt out per-invocation.
        let cfg = Config::build(&args(&["--no-daemonize"]), on()).unwrap();
        assert!(!cfg.daemonize);

        // overrides_with makes an explicit pair last-one-wins.
        let cfg = Config::build(&args(&["-d", "--no-daemonize"]), FileConfig::default()).unwrap();
        assert!(!cfg.daemonize);
        let cfg = Config::build(&args(&["--no-daemonize", "-d"]), FileConfig::default()).unwrap();
        assert!(cfg.daemonize);

        // Absent flag still lets the file decide.
        let cfg = Config::build(&args(&[]), on()).unwrap();
        assert!(cfg.daemonize);
    }

    #[test]
    fn file_animation_accepts_string_or_list() {
        let one = FileConfig::parse("animation = \"spiral\"\n").unwrap();
        assert_eq!(one.animation, Some(vec!["spiral".to_string()]));
        let many = FileConfig::parse("animation = [\"spiral\", \"flame\"]\n").unwrap();
        assert_eq!(
            many.animation,
            Some(vec!["spiral".to_string(), "flame".to_string()])
        );
    }

    #[test]
    fn cli_animation_list_and_cycle() {
        let cfg = from_cli(&["-A", "spiral,flame,worm", "--cycle", "30"]).unwrap();
        assert_eq!(cfg.animation.modes, vec!["spiral", "flame", "worm"]);
        assert_eq!(cfg.animation.cycle, Duration::from_secs(30));
        // Repeated flags accumulate too.
        let cfg = from_cli(&["-A", "spiral", "-A", "flame"]).unwrap();
        assert_eq!(cfg.animation.modes, vec!["spiral", "flame"]);
    }

    #[test]
    fn cli_overrides_file_animation_list() {
        let file = FileConfig::parse("animation = [\"spiral\", \"flame\"]\n").unwrap();
        let cfg = Config::build(&args(&["-A", "worm"]), file).unwrap();
        assert_eq!(cfg.animation.modes, vec!["worm".to_string()]);
    }

    #[test]
    fn random_keyword_expands_to_all_modes() {
        let all = crate::animation::AnimRegistry::new().available_modes();
        let cfg = from_cli(&["-A", "random"]).unwrap();
        assert_eq!(cfg.animation.modes.len(), all.len());
        assert!(cfg.animation.modes.len() > 1);
        // "all" is an alias.
        let cfg = from_cli(&["-A", "all"]).unwrap();
        assert_eq!(cfg.animation.modes.len(), all.len());
    }

    #[test]
    fn cycle_defaults_and_floors_at_one_second() {
        assert_eq!(
            from_cli(&["-A", "spiral"]).unwrap().animation.cycle,
            Duration::from_secs(60)
        );
        assert_eq!(
            from_cli(&["-A", "spiral", "--cycle", "0"])
                .unwrap()
                .animation
                .cycle,
            Duration::from_secs(1)
        );
    }

    #[test]
    fn cycle_above_maximum_is_rejected() {
        let err = from_cli(&["--cycle", &(MAX_CYCLE_SECS + 1).to_string()]).unwrap_err();
        assert!(err.contains("exceeds maximum"), "unexpected error: {err}");
    }

    #[test]
    fn file_values_are_validated() {
        let file = FileConfig::parse("[indicator]\nopacity = 7.0\n").unwrap();
        assert!(Config::build(&args(&[]), file).is_err());
    }

    #[test]
    fn from_args_reads_explicit_config_file() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        writeln!(
            std::fs::File::create(&path).unwrap(),
            "# test config\ncolor = \"112233\"\n[indicator]\nmode = \"fade\""
        )
        .unwrap();

        let cfg = Config::from_args(&args(&["-C", path.to_str().unwrap()])).unwrap();
        assert_eq!(cfg.background_color, Color::from_hex("112233").unwrap());

        let missing = dir.path().join("nope");
        assert_degraded(Config::from_args(&args(&["-C", missing.to_str().unwrap()])).unwrap());
    }

    fn assert_degraded(cfg: Config) {
        assert_eq!(cfg.background_color, Color::from_hex("#000000").unwrap());
        assert!(cfg.animation.modes.is_empty());
        assert_eq!(cfg.indicator.opacity, 1.0);
    }

    #[test]
    fn invalid_config_file_degrades_to_an_opaque_black_solid_background() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "not valid toml =").unwrap();

        assert_degraded(Config::from_args(&args(&["-C", path.to_str().unwrap()])).unwrap());
    }

    #[test]
    fn invalid_config_value_degrades_to_an_opaque_black_solid_background() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "[indicator]\nopacity = 5.0\n").unwrap();

        assert_degraded(Config::from_args(&args(&["-C", path.to_str().unwrap()])).unwrap());
    }

    #[test]
    fn invalid_cli_value_still_returns_an_error_with_a_bad_config_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "not valid toml =").unwrap();

        assert!(Config::from_args(&args(&[
            "-C",
            path.to_str().unwrap(),
            "--indicator-opacity",
            "5.0",
        ]))
        .is_err());
    }

    #[test]
    fn valid_config_file_is_not_degraded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "color = \"112233\"\nanimation = \"spiral\"\n[indicator]\nopacity = 0.5\n",
        )
        .unwrap();

        let cfg = Config::from_args(&args(&["-C", path.to_str().unwrap()])).unwrap();
        assert_eq!(cfg.background_color, Color::from_hex("112233").unwrap());
        assert_eq!(cfg.animation.modes, ["spiral"]);
        assert_eq!(cfg.indicator.opacity, 0.5);
    }
}
