pub const USER_HOME: &str = "<user-home>";

const NAME_SPILL_CHARS: usize = 128;

/// One line of vendor installer output made safe to show: `None` when the raw line carries a
/// credential, otherwise the line with each path under one of `homes` shown from `~` and every
/// other home-rooted path, in any spelling, replaced whole by `<user-home>`.
pub fn private_vendor_line(line: &str, homes: &[&str]) -> Option<String> {
    if carries_a_credential(line) {
        return None;
    }
    let mut text = line.to_owned();
    for home in homes {
        text = own_home_to_tilde(&text, home);
    }
    let own: Vec<Located> = homes.iter().filter_map(|home| locate(home)).collect();
    Some(private_paths(&text, &own))
}

fn carries_a_credential(line: &str) -> bool {
    super::shared::credential_flag(&line.replace(['\r', '\n'], " "))
        || super::runner::names_a_secret(line)
        || aac_core::scrub(line).as_str() != line
}

pub(crate) fn own_home_to_tilde(text: &str, home: &str) -> String {
    let mut text = text.to_owned();
    for form in super::shared::home_forms(home) {
        let Ok(pattern) = regex::Regex::new(&format!("(?i){}", regex::escape(&form))) else {
            continue;
        };
        let mut out = String::new();
        let mut last = 0;
        for found in pattern.find_iter(&text) {
            let next = text[found.end()..].chars().next();
            if next.is_none_or(|ch| {
                matches!(ch, '\\' | '/' | '"' | '\'' | ':' | ';' | ',' | ')') || ch.is_whitespace()
            }) {
                out.push_str(&text[last..found.start()]);
                out.push('~');
                last = found.end();
            }
        }
        out.push_str(&text[last..]);
        text = out;
    }
    text
}

fn is_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            '"' | '\''
                | '`'
                | ','
                | ';'
                | '('
                | ')'
                | '<'
                | '>'
                | '|'
                | '='
                | '['
                | ']'
                | '{'
                | '}'
        )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Root {
    Unix,
    Drive(char),
    Unc,
    Tilde,
}

struct Located {
    prefix_len: usize,
    root: Root,
    segments: Vec<String>,
    escaped: bool,
    named_tilde: bool,
}

fn locate(token: &str) -> Option<Located> {
    let slashed = token.replace('\\', "/");
    let starts = std::iter::once(0).chain(
        slashed
            .char_indices()
            .filter(|(_, ch)| *ch == ':')
            .map(|(at, _)| at + 1),
    );
    for start in starts {
        if let Some(found) = rooted_at(&slashed, start) {
            return Some(found);
        }
    }
    None
}

fn drive_at(text: &str) -> Option<(char, &str)> {
    let mut chars = text.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?;
    let rest = chars.as_str().strip_prefix(':')?;
    (rest.is_empty() || rest.starts_with('/')).then_some((letter.to_ascii_lowercase(), rest))
}

fn strip_ci<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

fn rooted_at(slashed: &str, start: usize) -> Option<Located> {
    let text = &slashed[start..];
    let (root, rest, named_tilde) = if start == 0 && text.starts_with("//") {
        let device = text[2..]
            .strip_prefix("?/")
            .or_else(|| text[2..].strip_prefix("./"));
        match device {
            Some(path) => match strip_ci(path, "unc/") {
                Some(unc) => (Root::Unc, unc, false),
                None => match drive_at(path) {
                    Some((letter, rest)) => (Root::Drive(letter), rest, false),
                    None => (Root::Unc, path, false),
                },
            },
            None => (Root::Unc, &text[2..], false),
        }
    } else if let Some((letter, rest)) = drive_at(text) {
        (Root::Drive(letter), rest, false)
    } else if text.starts_with('/') {
        (Root::Unix, text, false)
    } else if start == 0 && text.starts_with('~') {
        let first = text.split('/').next().unwrap_or_default();
        (Root::Tilde, &text[first.len()..], first != "~")
    } else {
        return None;
    };
    let mut segments: Vec<String> = Vec::new();
    let mut escaped = false;
    for segment in rest.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if segments.pop().is_none() {
                    escaped = true;
                }
            }
            other => segments.push(other.to_owned()),
        }
    }
    Some(Located {
        prefix_len: start,
        root,
        segments,
        escaped,
        named_tilde,
    })
}

fn same(left: &str, right: &str) -> bool {
    left.eq_ignore_ascii_case(right)
}

fn under_own_home<'a>(path: &'a Located, own: &[Located]) -> Option<&'a [String]> {
    own.iter().find_map(|home| {
        let root_matches = home.root == path.root && home.root != Root::Tilde;
        let inside = path.segments.len() >= home.segments.len()
            && home
                .segments
                .iter()
                .zip(&path.segments)
                .all(|(left, right)| same(left, right));
        (root_matches && inside).then(|| &path.segments[home.segments.len()..])
    })
}

fn user_name_index(path: &Located) -> Option<Option<usize>> {
    let lower: Vec<String> = path
        .segments
        .iter()
        .map(|segment| segment.to_ascii_lowercase())
        .collect();
    let names_home =
        |at: usize| matches!(lower.get(at).map(String::as_str), Some("home" | "users"));
    match path.root {
        Root::Tilde => (path.escaped || path.named_tilde).then_some(None),
        Root::Unix if lower.first().is_some_and(|first| first == "root") => Some(None),
        Root::Unix | Root::Drive(_) => (names_home(0) && lower.len() >= 2).then_some(Some(1)),
        Root::Unc => (1..lower.len().saturating_sub(1))
            .find(|at| names_home(*at))
            .map(|at| Some(at + 1)),
    }
}

enum Token {
    Plain,
    Own(String),
    UserHome { prefix_len: usize, open_name: bool },
}

fn classify(token: &str, own: &[Located]) -> Token {
    let Some(path) = locate(token) else {
        return Token::Plain;
    };
    if path.root == Root::Tilde && !path.escaped && !path.named_tilde {
        return Token::Plain;
    }
    if let Some(rest) = under_own_home(&path, own) {
        let separator = if token[path.prefix_len..].contains('\\') {
            '\\'
        } else {
            '/'
        };
        let mut shown = format!("{}~", &token[..path.prefix_len]);
        for segment in rest {
            shown.push(separator);
            shown.push_str(segment);
        }
        return Token::Own(shown);
    }
    match user_name_index(&path) {
        Some(name) => Token::UserHome {
            prefix_len: path.prefix_len,
            open_name: name.is_some_and(|at| at + 1 == path.segments.len())
                && !token.ends_with(['/', '\\']),
        },
        None => Token::Plain,
    }
}

fn name_spill(after: &str) -> usize {
    if !after.starts_with(' ') {
        return 0;
    }
    let mut used = 0;
    for (count, ch) in after.chars().enumerate() {
        if count == NAME_SPILL_CHARS || matches!(ch, '"' | '\'' | '\r' | '\n' | '|') {
            return after[..used].trim_end().len();
        }
        if matches!(ch, '/' | '\\') {
            return used
                + after[used..]
                    .find(is_delimiter)
                    .unwrap_or(after.len() - used);
        }
        used += ch.len_utf8();
    }
    after.trim_end().len()
}

fn private_paths(text: &str, own: &[Located]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(|ch: char| !is_delimiter(ch)) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(is_delimiter).unwrap_or(rest.len());
        let token = &rest[..end];
        let used = match classify(token, own) {
            Token::Plain => {
                out.push_str(token);
                end
            }
            Token::Own(shown) => {
                out.push_str(&shown);
                end
            }
            Token::UserHome {
                prefix_len,
                open_name,
            } => {
                out.push_str(&token[..prefix_len]);
                out.push_str(USER_HOME);
                if open_name {
                    end + name_spill(&rest[end..])
                } else {
                    end
                }
            }
        };
        rest = &rest[used..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(line: &str, homes: &[&str]) -> String {
        private_vendor_line(line, homes).expect("a line without a credential")
    }

    #[test]
    fn a_home_path_keeps_no_user_name_in_any_spelling() {
        for line in [
            "write /home/example-user/x",
            "write /home//example-user/x",
            "write /home/./example-user/x",
            "write /Users//example-user/x",
            "write /Users/example-user/../example-user/x",
            "write /USERS/example-user/x",
            "write /root/.grok/x",
            r"write C:\Users\example-user\x",
            r"write C:\Users\\example-user\x",
            "write C:/Users/example-user/x",
            r"write \\?\C:\Users\example-user\x",
            r"write \\?\UNC\server\share\Users\example-user\x",
            r"write \\server\profiles\Users\example-user\x",
            r"write \\wsl.localhost\Ubuntu\home\example-user\x",
            "write ~example-user/x",
        ] {
            assert_eq!(shown(line, &[]), "write <user-home>", "{line}");
        }
        assert_eq!(
            shown("write file:///home/example-user/x", &[]),
            "write file:<user-home>"
        );
        assert_eq!(
            shown("write --path=/home/example-user/x", &[]),
            "write --path=<user-home>"
        );
    }

    #[test]
    fn a_user_name_with_spaces_is_hidden_up_to_the_rest_of_its_path() {
        assert_eq!(
            shown(
                r"write C:\Users\Example User\.grok\bin\agent-host.exe now",
                &[]
            ),
            "write <user-home> now"
        );
        assert_eq!(
            shown("write /Users/example user | next", &[]),
            "write <user-home> | next"
        );
        assert_eq!(
            shown(r#"write "C:\Users\example-user" now"#, &[]),
            r#"write "<user-home>" now"#
        );
    }

    #[test]
    fn the_own_home_becomes_a_tilde_in_any_spelling_and_cannot_escape_it() {
        let home = "/home/me";
        assert_eq!(shown("at /home/me/.grok/x", &[home]), "at ~/.grok/x");
        assert_eq!(shown("at /home//me/./.grok/x", &[home]), "at ~/.grok/x");
        assert_eq!(
            shown("at /home/me/../example-user/x", &[home]),
            "at <user-home>"
        );
        assert_eq!(shown("at ~/../example-user/x", &[]), "at <user-home>");
        assert_eq!(shown("at ~/.grok/x", &[]), "at ~/.grok/x");
        let windows = r"C:\Users\Me Too";
        assert_eq!(
            shown(r"at C:\Users\Me Too\.grok\x.exe", &[windows]),
            r"at ~\.grok\x.exe"
        );
        assert_eq!(
            shown(r"at c:/users//me too/.grok/x.exe", &[windows]),
            "at <user-home>"
        );
    }

    #[test]
    fn ordinary_text_and_other_paths_stay() {
        for line in [
            "error: could not reach the update source",
            "wrote /opt/grok/bin/agent-host and /usr/local/bin/grok",
            r"wrote C:\Program Files\Grok\x.exe",
            "see https://example.com/home/docs",
            "2.0.9~rc1 is newer",
        ] {
            assert_eq!(shown(line, &[]), line);
        }
    }

    #[test]
    fn a_line_with_a_credential_is_dropped_before_any_path_rewrite() {
        for line in [
            r#"error: profile C:\Users\example-user token="inert-fixture-7f3a""#,
            "error: /home/example-user --api-key inert-fixture-7f3a",
            "error: Authorization: Bearer inert-fixture-7f3a",
        ] {
            assert_eq!(private_vendor_line(line, &[]), None, "{line}");
        }
    }
}
