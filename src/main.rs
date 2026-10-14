use git2::Repository;
use serde::Deserialize;
use std::io::{self, Read};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Deserialize)]
struct Input {
    workspace: Workspace,
    model: Option<Model>,
    effort: Option<Effort>,
    cost: Option<Cost>,
    context_window: Option<ContextWindow>,
    rate_limits: Option<RateLimits>,
}

#[derive(Deserialize)]
struct Workspace {
    current_dir: String,
}

#[derive(Deserialize)]
struct Model {
    display_name: String,
}

#[derive(Deserialize)]
struct Effort {
    level: String,
}

#[derive(Deserialize)]
struct Cost {
    total_cost_usd: f64,
}

#[derive(Deserialize)]
struct ContextWindow {
    context_window_size: Option<u64>,
    used_percentage: Option<f64>,
}

#[derive(Deserialize)]
struct RateLimits {
    five_hour: Option<RateLimitWindow>,
    seven_day: Option<RateLimitWindow>,
    spend_limit: Option<SpendLimit>,
}

#[derive(Deserialize)]
struct RateLimitWindow {
    used_percentage: Option<f64>,
    resets_at: Option<u64>,
}

/// Claude apps gateway spend limit. The dollar fields arrive in a separate,
/// slower request, so they can be absent while `used_percentage` is present.
#[derive(Deserialize)]
struct SpendLimit {
    used_percentage: Option<f64>,
    resets_at: Option<u64>,
    used_usd: Option<f64>,
    limit_usd: Option<f64>,
    period: Option<String>,
}

// Monokai Pro palette at ~60% brightness
const GREEN: &str = "\x1b[38;2;122;158;86m";
const CYAN: &str = "\x1b[38;2;90;158;160m";
const PURPLE: &str = "\x1b[38;2;122;109;176m";
const YELLOW: &str = "\x1b[38;2;176;154;66m";
const LIGHT_GRAY: &str = "\x1b[37m";
const GRAY: &str = "\x1b[90m";
const RED: &str = "\x1b[38;2;176;67;94m";
const ORANGE: &str = "\x1b[38;2;174;105;71m";
const RESET: &str = "\x1b[0m";

// Repo mark: shape x color = 72 combinations. Single-codepoint, one column wide,
// and without an emoji presentation, so terminals agree on their width.
const MARK_SHAPES: [&str; 12] = ["●", "■", "▲", "▼", "◆", "★", "✚", "✦", "✿", "◐", "✱", "⬢"];
const MARK_COLORS: [&str; 6] = [RED, ORANGE, YELLOW, GREEN, CYAN, PURPLE];

struct GitInfo {
    repo_name: Option<String>,
    branch: String,
}

fn git_info(path: &str) -> Option<GitInfo> {
    let repo = Repository::discover(path).ok()?;
    let repo_name = repo
        .workdir()
        .and_then(|dir| dir.file_name())
        .map(|name| name.to_string_lossy().into_owned());
    let head = repo.head().ok()?;
    let branch = head.shorthand()?.to_string();

    let dirty = repo
        .statuses(Some(
            git2::StatusOptions::new()
                .include_untracked(true)
                .exclude_submodules(true),
        ))
        .ok()
        .map_or(false, |s| !s.is_empty());

    let dirty_marker = if dirty { "*" } else { "" };
    Some(GitInfo {
        repo_name,
        branch: format!("{PURPLE}{}{dirty_marker}{RESET}", branch),
    })
}

/// Deterministic shape + color for a repo name (32-bit FNV-1a over its UTF-8 bytes).
fn repo_mark(name: &str) -> String {
    let hash = name.bytes().fold(0x811c9dc5u32, |h, b| {
        (h ^ b as u32).wrapping_mul(0x01000193)
    }) as usize;
    let shape = MARK_SHAPES[hash % MARK_SHAPES.len()];
    let color = MARK_COLORS[hash / MARK_SHAPES.len() % MARK_COLORS.len()];
    format!("{color}{shape}{RESET}")
}

/// Green below 50%, yellow below 80%, red from 80%.
fn usage_color(pct: f64) -> &'static str {
    if pct >= 80.0 {
        RED
    } else if pct >= 50.0 {
        YELLOW
    } else {
        GREEN
    }
}

/// Once a limit is red, how long until it resets: ` ↻1h20m`.
fn reset_suffix(pct: f64, resets_at: Option<u64>, now: u64) -> String {
    resets_at
        .filter(|&at| pct >= 80.0 && at > now)
        .map(|at| format!(" {GRAY}↻{}{RESET}", human_duration(at - now)))
        .unwrap_or_default()
}

/// Whole dollars, or cents below $10: `$314`, `$4.50`.
fn usd(v: f64) -> String {
    if v < 10.0 {
        format!("${v:.2}")
    } else {
        format!("${v:.0}")
    }
}

/// Compact time left: `2d3h`, `1h20m`, `45m`, `<1m`.
fn human_duration(secs: u64) -> String {
    let (days, hours, mins) = (secs / 86400, secs % 86400 / 3600, secs % 3600 / 60);
    if days > 0 {
        format!("{days}d{hours}h")
    } else if hours > 0 {
        format!("{hours}h{mins}m")
    } else if mins > 0 {
        format!("{mins}m")
    } else {
        "<1m".to_string()
    }
}

fn human_tokens(n: u64) -> String {
    if n >= 1_000_000 {
        let m = format!("{:.1}", n as f64 / 1_000_000.0);
        format!("{}M", m.strip_suffix(".0").unwrap_or(&m))
    } else if n >= 10_000 {
        format!("{}k", n / 1000)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        format!("{}", n)
    }
}

fn short_path(path: &str) -> String {
    if path == "/" {
        return "/".to_string();
    }
    let components: Vec<&str> = path.rsplitn(3, '/').collect();
    match components.len() {
        0 => path.to_string(),
        1 => components[0].to_string(),
        2 => {
            if components[1].is_empty() {
                components[0].to_string()
            } else {
                format!("{}/{}", components[1], components[0])
            }
        }
        _ => {
            format!("{}/{}", components[1], components[0])
        }
    }
}

fn main() {
    let mut buf = String::new();
    if io::stdin().read_to_string(&mut buf).is_err() {
        return;
    }
    let input: Input = match serde_json::from_str(&buf) {
        Ok(v) => v,
        Err(_) => return,
    };

    let sep = format!(" {GRAY}|{RESET} ");
    let mut segments: Vec<String> = Vec::new();

    // Model name + effort level
    if let Some(ref model) = input.model {
        let effort_suffix = input
            .effort
            .as_ref()
            .map(|e| format!(" {GRAY}({RESET}{YELLOW}{}{RESET}{GRAY}){RESET}", e.level))
            .unwrap_or_default();
        segments.push(format!(
            "{GREEN}{}{RESET}{effort_suffix}",
            model.display_name
        ));
    }

    let git = git_info(&input.workspace.current_dir);

    // Repo mark + short path
    let mark = git
        .as_ref()
        .and_then(|g| g.repo_name.as_deref())
        .map(|name| format!("{} ", repo_mark(name)))
        .unwrap_or_default();
    segments.push(format!(
        "{mark}{CYAN}{}{RESET}",
        short_path(&input.workspace.current_dir)
    ));

    // Git branch + dirty
    if let Some(git) = git {
        segments.push(git.branch);
    }

    // Context window usage
    if let Some(ref ctx) = input.context_window {
        if let (Some(pct), Some(window)) = (ctx.used_percentage, ctx.context_window_size) {
            let ctx_str = format!("{:.0}%/{} ctx", pct, human_tokens(window));
            segments.push(format!("{YELLOW}{ctx_str}{RESET}"));
        }
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());

    // Subscription rate limit usage (Pro/Max only; each window may be absent)
    if let Some(ref limits) = input.rate_limits {
        let windows: Vec<String> = [("5h", &limits.five_hour), ("7d", &limits.seven_day)]
            .into_iter()
            .filter_map(|(label, window)| {
                let window = window.as_ref()?;
                let pct = window.used_percentage?;
                Some(format!(
                    "{}{:.0}%{RESET}{GRAY}/{label}{RESET}{}",
                    usage_color(pct),
                    pct,
                    reset_suffix(pct, window.resets_at, now)
                ))
            })
            .collect();
        if !windows.is_empty() {
            segments.push(windows.join(" "));
        }
    }

    // Claude apps gateway spend limit: dollars once the gateway reports them, else the percentage
    if let Some(spend) = input
        .rate_limits
        .as_ref()
        .and_then(|l| l.spend_limit.as_ref())
    {
        if let Some(pct) = spend.used_percentage {
            let color = usage_color(pct);
            let body = match (spend.used_usd, spend.limit_usd) {
                (Some(used), Some(limit)) => {
                    let period = match spend.period.as_deref() {
                        Some("daily") => "/day",
                        Some("weekly") => "/wk",
                        Some("monthly") => "/mo",
                        _ => "",
                    };
                    format!(
                        "{color}{}/{}{RESET}{GRAY}{period}{RESET}",
                        usd(used),
                        usd(limit)
                    )
                }
                _ => format!("{color}{pct:.0}%{RESET}{GRAY} spend{RESET}"),
            };
            segments.push(format!("{body}{}", reset_suffix(pct, spend.resets_at, now)));
        }
    }

    // Session cost: what it would be at API list price (not what a subscription pays)
    if let Some(ref cost) = input.cost {
        segments.push(format!(
            "{GRAY}~{RESET}{LIGHT_GRAY}${:.2}{RESET}",
            cost.total_cost_usd
        ));
    }

    print!("{}", segments.join(&sep));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_usage_color_thresholds() {
        assert_eq!(usage_color(0.0), GREEN);
        assert_eq!(usage_color(49.9), GREEN);
        assert_eq!(usage_color(50.0), YELLOW);
        assert_eq!(usage_color(79.9), YELLOW);
        assert_eq!(usage_color(80.0), RED);
        assert_eq!(usage_color(100.0), RED);
    }

    #[test]
    fn test_human_duration() {
        assert_eq!(human_duration(30), "<1m");
        assert_eq!(human_duration(45 * 60), "45m");
        assert_eq!(human_duration(3600 + 20 * 60 + 59), "1h20m");
        assert_eq!(human_duration(2 * 86400 + 3 * 3600 + 120), "2d3h");
    }

    #[test]
    fn test_usd() {
        assert_eq!(usd(314.12), "$314");
        assert_eq!(usd(500.0), "$500");
        assert_eq!(usd(4.5), "$4.50");
    }

    #[test]
    fn test_human_tokens_small() {
        assert_eq!(human_tokens(847), "847");
    }

    #[test]
    fn test_human_tokens_low_k() {
        assert_eq!(human_tokens(1234), "1.2k");
    }

    #[test]
    fn test_human_tokens_mid_k() {
        assert_eq!(human_tokens(42000), "42k");
    }

    #[test]
    fn test_human_tokens_millions() {
        assert_eq!(human_tokens(1_523_400), "1.5M");
    }

    #[test]
    fn test_human_tokens_whole_millions() {
        assert_eq!(human_tokens(1_000_000), "1M");
    }

    #[test]
    fn test_human_tokens_zero() {
        assert_eq!(human_tokens(0), "0");
    }

    #[test]
    fn test_short_path_two_components() {
        assert_eq!(
            short_path("/Users/selkie/src/github.com/tinnet/ccline"),
            "tinnet/ccline"
        );
    }

    #[test]
    fn test_short_path_one_component() {
        assert_eq!(short_path("/tmp"), "tmp");
    }

    #[test]
    fn test_short_path_root() {
        assert_eq!(short_path("/"), "/");
    }

    // Pinned values: bench/ccline.sh implements the same hash and must agree.
    #[test]
    fn test_repo_mark_pinned() {
        assert_eq!(repo_mark("ccline"), format!("{YELLOW}◐{RESET}"));
        assert_eq!(repo_mark("dotfiles"), format!("{ORANGE}▼{RESET}"));
        assert_eq!(repo_mark("naïve"), format!("{ORANGE}✦{RESET}"));
    }

    #[test]
    fn test_repo_mark_anagrams_differ() {
        assert_ne!(repo_mark("api"), repo_mark("pia"));
    }
}
