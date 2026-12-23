/// Quotes `s` as one POSIX shell word. Words made only of characters the shell
/// never interprets stay bare; everything else (including the empty string) is
/// single-quoted with embedded `'` written as `'\''`.
pub fn quote(s: &str) -> String {
    let bare = !s.is_empty()
        && s.chars()
            .all(|c| c.is_alphanumeric() || "-_./:@+,".contains(c));
    if bare {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_words_stay_bare() {
        assert_eq!(quote("/home/me/file.txt"), "/home/me/file.txt");
        assert_eq!(quote("-rf"), "-rf");
        assert_eq!(quote("größe.txt"), "größe.txt");
    }

    #[test]
    fn empty_is_quoted() {
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn spaces_and_unicode_symbols_are_quoted() {
        assert_eq!(quote("my file"), "'my file'");
        assert_eq!(quote("commit: 修复 bug"), "'commit: 修复 bug'");
    }

    #[test]
    fn single_quotes_are_escaped() {
        assert_eq!(quote("it's a test"), "'it'\\''s a test'");
        assert_eq!(quote("'a' 'b'"), "''\\''a'\\'' '\\''b'\\'''");
    }

    #[test]
    fn metacharacters_are_inert() {
        assert_eq!(quote("$(rm -rf /)"), "'$(rm -rf /)'");
        assert_eq!(quote("`whoami`"), "'`whoami`'");
        assert_eq!(quote("$HOME"), "'$HOME'");
        assert_eq!(quote("a=b"), "'a=b'");
        assert_eq!(quote("a;b"), "'a;b'");
    }

    #[test]
    fn newline_and_backslash_are_quoted() {
        assert_eq!(quote("line1\nline2"), "'line1\nline2'");
        assert_eq!(quote("C:\\path\\to\\file"), "'C:\\path\\to\\file'");
    }
}
