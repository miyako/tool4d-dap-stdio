//! Remote↔local source path mapping (DESIGN.md §16.2).
//!
//! 4D may report source paths that differ from the developer's local
//! filesystem (containers, network shares, different mount points).
//! `[[source_mappings]]` entries declare `remote` → `local` pairs; the
//! longest matching prefix wins, making the result deterministic.

use crate::config::SourceMapping;

/// Compiled, normalized mapping table.
#[derive(Debug, Clone, Default)]
pub struct SourceMap {
    /// `(remote_prefix, local_prefix)` pairs sorted by descending remote
    /// prefix length so the most specific mapping wins.
    mappings: Vec<(String, String)>,
    /// Case-insensitive fallback for case-insensitive filesystems
    /// (macOS/Windows). Exact matches always win over folded ones.
    case_insensitive: bool,
}

impl SourceMap {
    pub fn new(mappings: &[SourceMapping]) -> Self {
        let mut pairs: Vec<(String, String)> = mappings
            .iter()
            .map(|m| (normalize(&m.remote), normalize(&m.local)))
            .filter(|(r, _)| !r.is_empty())
            .collect();
        pairs.sort_by_key(|a| std::cmp::Reverse(a.0.len()));
        Self {
            mappings: pairs,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            case_insensitive: true,
            #[cfg(not(any(target_os = "macos", target_os = "windows")))]
            case_insensitive: false,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.mappings.is_empty()
    }

    /// Map a debugger-reported (remote) path to the local equivalent.
    /// Returns `None` when no mapping applies — callers keep the original.
    pub fn to_local(&self, remote: &str) -> Option<String> {
        self.translate(remote, |m| &m.0, |m| &m.1)
    }

    /// Map a local path to the remote path the adapter expects
    /// (reverse lookup for breakpoint sources).
    pub fn to_remote(&self, local: &str) -> Option<String> {
        self.translate(local, |m| &m.1, |m| &m.0)
    }

    fn translate(
        &self,
        path: &str,
        from: impl Fn(&(String, String)) -> &String,
        to: impl Fn(&(String, String)) -> &String,
    ) -> Option<String> {
        let norm = normalize(path);
        for m in &self.mappings {
            let prefix = from(m);
            if let Some(rest) = strip_prefix(&norm, prefix) {
                return Some(rejoin(to(m), rest));
            }
        }
        if self.case_insensitive {
            let folded = norm.to_lowercase();
            for m in &self.mappings {
                let prefix = from(m);
                if strip_prefix(&folded, &prefix.to_lowercase()).is_some() {
                    // Slice the original path at the prefix length; folding
                    // is length-preserving for the ASCII paths 4D reports.
                    if let Some(rest) = norm.get(prefix.len()..) {
                        return Some(rejoin(to(m), rest.strip_prefix('/').unwrap_or(rest)));
                    }
                }
            }
        }
        None
    }
}

/// Normalize separators and trailing slashes. Preserves case.
fn normalize(path: &str) -> String {
    let unified = path.replace('\\', "/");
    let trimmed = unified.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

/// If `path` equals `prefix` or starts with `prefix/`, return the
/// remainder without the leading slash (`""` when equal).
fn strip_prefix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if path == prefix {
        return Some("");
    }
    path.strip_prefix(prefix).and_then(|r| r.strip_prefix('/'))
}

/// Recombine a mapped prefix with the unmatched remainder.
fn rejoin(target: &str, rest: &str) -> String {
    let t = target.trim_end_matches('/');
    if rest.is_empty() {
        if t.is_empty() {
            "/".to_string()
        } else {
            t.to_string()
        }
    } else {
        format!("{t}/{rest}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(remote: &str, local: &str) -> SourceMap {
        SourceMap::new(&[SourceMapping {
            remote: remote.to_string(),
            local: local.to_string(),
        }])
    }

    #[test]
    fn translates_prefix_and_file() {
        let m = map("/srv/proj", "/Users/dev/proj");
        assert_eq!(
            m.to_local("/srv/proj/Sources/foo.4dm").as_deref(),
            Some("/Users/dev/proj/Sources/foo.4dm")
        );
        assert_eq!(m.to_local("/srv/proj"), Some("/Users/dev/proj".to_string()));
        assert_eq!(
            m.to_remote("/Users/dev/proj/Sources/foo.4dm").as_deref(),
            Some("/srv/proj/Sources/foo.4dm")
        );
    }

    #[test]
    fn unmatched_paths_pass_through() {
        let m = map("/srv/proj", "/Users/dev/proj");
        assert!(m.to_local("/other/x.4dm").is_none());
        // Prefix must match on a path boundary, not a string prefix.
        assert!(m.to_local("/srv/project2/x.4dm").is_none());
    }

    #[test]
    fn longest_prefix_wins() {
        let m = SourceMap::new(&[
            SourceMapping {
                remote: "/srv".into(),
                local: "/a".into(),
            },
            SourceMapping {
                remote: "/srv/proj".into(),
                local: "/b".into(),
            },
        ]);
        assert_eq!(m.to_local("/srv/proj/x").as_deref(), Some("/b/x"));
        assert_eq!(m.to_local("/srv/other/x").as_deref(), Some("/a/other/x"));
    }

    #[test]
    fn normalizes_separators_and_trailing_slash() {
        let m = map("C:\\proj\\", "/local/proj");
        assert_eq!(
            m.to_local("C:/proj/a/b.4dm").as_deref(),
            Some("/local/proj/a/b.4dm")
        );
    }
}
