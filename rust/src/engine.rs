//! URL routing and download options shared by `music` and `queue`.

use crate::{apple, config::Config, util, youtube};

#[derive(Clone, Debug, Default)]
pub struct DownloadOptions {
    pub format: Option<String>,
    pub apple_codec: Option<String>,
    pub apple_priority: Option<String>,
    pub to_flac: Option<bool>,
    pub dir: Option<String>,
    pub aria2c: Option<bool>,
}

pub fn is_apple_url(u: &str) -> bool {
    let lower = u.to_lowercase();
    lower.starts_with("https://music.apple.com")
        || lower.starts_with("http://music.apple.com")
        || lower.starts_with("https://itunes.apple.com")
        || lower.starts_with("https://geo.music.apple.com")
}

fn need(args: &[String], i: &mut usize, flag: &str) -> Result<String, String> {
    *i += 1;
    args.get(*i)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

/// Parse `music` options and positional URLs.
pub fn parse_args(args: &[String]) -> Result<(DownloadOptions, Vec<String>), String> {
    let mut o = DownloadOptions::default();
    let mut urls = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "--format" => {
                let f = need(args, &mut i, "--format")?;
                if !youtube::FORMATS.contains(&f.as_str()) {
                    return Err(format!(
                        "unknown --format '{f}' (use {})",
                        youtube::FORMATS.join("|")
                    ));
                }
                o.format = Some(f);
            }
            "--apple-codec" => {
                let c = need(args, &mut i, "--apple-codec")?;
                if !apple::CODECS.contains(&c.as_str()) {
                    return Err(format!("unknown --apple-codec '{c}'"));
                }
                o.apple_codec = Some(c);
            }
            "--apple-priority" => {
                let p = need(args, &mut i, "--apple-priority")?;
                validate_priority(&p)?;
                o.apple_priority = Some(p);
            }
            "--to-flac" => o.to_flac = Some(true),
            "--no-flac" => o.to_flac = Some(false),
            "--dir" => o.dir = Some(need(args, &mut i, "--dir")?),
            "--aria2c" => o.aria2c = Some(true),
            "--no-aria2c" => o.aria2c = Some(false),
            "--" => {
                urls.extend(args[i + 1..].iter().cloned());
                break;
            }
            "-h" | "--help" => return Err("help".into()),
            other if other.starts_with('-') => {
                return Err(format!("unknown option: {other}"));
            }
            other => urls.push(other.to_string()),
        }
        i += 1;
    }
    Ok((o, urls))
}

pub fn validate_priority(p: &str) -> Result<(), String> {
    for tok in p.split(',') {
        if !apple::CODECS.contains(&tok.trim()) {
            return Err(format!(
                "unknown codec '{}' in --apple-priority",
                tok.trim()
            ));
        }
    }
    Ok(())
}

/// Download a mixed URL list. Returns true when every provider succeeded.
pub fn download_all(urls: &[String], cfg: &Config, opts: &DownloadOptions) -> bool {
    let mut valid = Vec::new();
    for u in urls {
        let u = u.trim().to_string();
        if u.is_empty() {
            continue;
        }
        if !util::valid_url(&u) {
            eprintln!("skipping invalid URL: {u}");
            continue;
        }
        valid.push(u);
    }
    if valid.is_empty() {
        eprintln!("No valid URLs.");
        return false;
    }
    let (apple_urls, other_urls): (Vec<String>, Vec<String>) =
        valid.into_iter().partition(|u| is_apple_url(u));
    let mut ok = true;
    if !apple_urls.is_empty() {
        let aopts = apple::Options {
            codec: opts.apple_codec.clone(),
            priority: opts.apple_priority.clone(),
            to_flac: opts.to_flac,
            dir: opts.dir.clone(),
        };
        if let Err(e) = apple::download(&apple_urls, cfg, &aopts) {
            eprintln!("Apple error: {e}");
            ok = false;
        }
    }
    if !other_urls.is_empty() {
        let yopts = youtube::Options {
            format: opts.format.clone(),
            dir: opts.dir.clone(),
            aria2c: opts.aria2c,
        };
        if let Err(e) = youtube::download(&other_urls, cfg, &yopts) {
            eprintln!("YouTube error: {e}");
            ok = false;
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_apple_links() {
        assert!(is_apple_url("https://music.apple.com/us/album/x/1"));
        assert!(is_apple_url("https://itunes.apple.com/us/album/1"));
        assert!(!is_apple_url("https://music.youtube.com/watch?v=x"));
    }

    #[test]
    fn parses_flags_and_urls() {
        let args: Vec<String> = [
            "--format",
            "flac",
            "--apple-codec",
            "alac-hires",
            "--to-flac",
            "https://music.youtube.com/watch?v=x",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let (o, urls) = parse_args(&args).unwrap();
        assert_eq!(o.format.as_deref(), Some("flac"));
        assert_eq!(o.apple_codec.as_deref(), Some("alac-hires"));
        assert_eq!(o.to_flac, Some(true));
        assert_eq!(urls.len(), 1);
    }
}
