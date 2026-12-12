//! The files a shell command writes, read from its words without running it: the redirections (`>`, `>>`, `>|`,
//! `&>`, `N>`) and the operands of the common writing commands (`tee`, `sed -i`, `perl -i`, `mv`, `cp` onto its
//! last operand, `rm`, `truncate`, `dd of=`), also inside `sh -c`/`bash -c`. Reads and every other command name no
//! target. The scan covers the usual forms, not every shell program (`find -delete`, `xargs`, scripts and paths held
//! in variables are not seen), so a guard built on it is a first line, not the only one.

/// The commands that write every operand they are given.
const WRITE_ALL: &[&str] = &["tee", "mv", "rm", "rmdir", "shred", "unlink"];

/// The shells whose `-c` string is itself a command.
const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh"];

/// The words that run the command after them (with their own options first).
const WRAPPERS: &[&str] = &["sudo", "env", "command", "nice", "nohup", "time", "exec", "doas"];

/// How deep `sh -c` strings are followed.
const DEPTH: usize = 4;

/// A lexed piece of a command line.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// A word, its quotes taken out.
    Word(String),
    /// The end of a simple command (`;`, `&&`, `||`, `|`, `&`, a newline, a parenthesis or a backtick).
    Break,
    /// An output redirection: the next word is the file written.
    Out,
    /// A redirection whose next word is not a file written (input, here-document, a duplicated descriptor).
    Other,
}

/// The lexer's state: the tokens so far and the word being read.
#[derive(Default)]
struct Lexer {
    tokens: Vec<Token>,
    word: String,
    /// Whether a word is open (an empty quoted word counts).
    open: bool,
}

impl Lexer {
    fn end_word(&mut self) {
        if self.open {
            self.tokens.push(Token::Word(std::mem::take(&mut self.word)));
            self.open = false;
        }
    }

    fn push(&mut self, token: Token) {
        self.end_word();
        self.tokens.push(token);
    }

    fn take(&mut self, c: char) {
        self.word.push(c);
        self.open = true;
    }
}

/// The tokens of `text`, with shell quoting (`'…'`, `"…"`, `\\`) and comments taken out.
fn lex(text: &str) -> Vec<Token> {
    let mut lx = Lexer::default();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ' ' | '\t' => lx.end_word(),
            '\n' | ';' | '|' | '(' | ')' | '`' => lx.push(Token::Break),
            '#' if !lx.open => {
                while chars.peek().is_some_and(|&n| n != '\n') {
                    chars.next();
                }
            }
            '\'' => {
                lx.open = true;
                for n in chars.by_ref() {
                    if n == '\'' {
                        break;
                    }
                    lx.word.push(n);
                }
            }
            '"' => {
                lx.open = true;
                while let Some(n) = chars.next() {
                    match n {
                        '"' => break,
                        '\\' => match chars.next() {
                            Some(e @ ('"' | '\\' | '$' | '`')) => lx.word.push(e),
                            Some('\n') | None => {}
                            Some(e) => {
                                lx.word.push('\\');
                                lx.word.push(e);
                            }
                        },
                        other => lx.word.push(other),
                    }
                }
            }
            '\\' => match chars.next() {
                Some('\n') | None => {}
                Some(n) => lx.take(n),
            },
            '&' => {
                if chars.peek() == Some(&'>') {
                    chars.next();
                    if chars.peek() == Some(&'>') {
                        chars.next();
                    }
                    lx.push(Token::Out);
                } else {
                    lx.push(Token::Break);
                }
            }
            '>' => {
                // a descriptor number before it (`2>`) is not a word
                if lx.open && !lx.word.is_empty() && lx.word.bytes().all(|b| b.is_ascii_digit()) {
                    lx.word.clear();
                    lx.open = false;
                }
                match chars.peek() {
                    Some('>' | '|') => {
                        chars.next();
                        lx.push(Token::Out);
                    }
                    Some('&') => {
                        chars.next();
                        lx.push(Token::Other);
                    }
                    _ => lx.push(Token::Out),
                }
            }
            '<' => {
                if lx.open && !lx.word.is_empty() && lx.word.bytes().all(|b| b.is_ascii_digit()) {
                    lx.word.clear();
                    lx.open = false;
                }
                while chars.peek().is_some_and(|&n| matches!(n, '<' | '&' | '-')) {
                    chars.next();
                }
                lx.push(Token::Other);
            }
            other => lx.take(other),
        }
    }
    lx.end_word();
    lx.tokens
}

/// Whether `word` assigns a variable (`NAME=value`).
fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    })
}

/// The operands of `args`: the words that are not options (every word after `--`).
fn operands(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = false;
    for arg in args {
        if rest || !arg.starts_with('-') || arg == "-" {
            out.push(arg.clone());
        } else if arg == "--" {
            rest = true;
        }
    }
    out
}

/// The files `sed` writes: its operands when it edits in place, without the script when no `-e`/`-f` gave it.
fn sed(args: &[String]) -> Vec<String> {
    let mut in_place = false;
    let mut script_given = false;
    let mut files = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "--in-place" || arg.starts_with("--in-place=") {
            in_place = true;
        } else if matches!(arg.as_str(), "-e" | "--expression" | "-f" | "--file") {
            script_given = true;
            words.next();
        } else if arg.starts_with("--expression=") || arg.starts_with("--file=") {
            script_given = true;
        } else if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty() && !c.starts_with('-')) {
            let flags: String = cluster.chars().take_while(char::is_ascii_alphabetic).collect();
            in_place |= flags.contains('i');
            if flags.ends_with('e') || flags.ends_with('f') {
                script_given = true;
                words.next();
            }
        } else if !arg.starts_with('-') {
            files.push(arg.clone());
        }
    }
    if !in_place {
        return Vec::new();
    }
    if !script_given && !files.is_empty() {
        files.remove(0);
    }
    files
}

/// The files `perl` writes: its operands when `-i` edits in place, without the program when no `-e` gave it.
fn perl(args: &[String]) -> Vec<String> {
    let mut in_place = false;
    let mut script_given = false;
    let mut files = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if let Some(cluster) = arg.strip_prefix('-').filter(|c| !c.is_empty() && !c.starts_with('-')) {
            let flags: String = cluster.chars().take_while(char::is_ascii_alphabetic).collect();
            in_place |= flags.contains('i');
            if flags.ends_with('e') || flags.ends_with('E') {
                script_given = true;
                words.next();
            }
        } else if !arg.starts_with('-') {
            files.push(arg.clone());
        }
    }
    if !in_place {
        return Vec::new();
    }
    if !script_given && !files.is_empty() {
        files.remove(0);
    }
    files
}

/// The files `truncate` writes: its operands, without the values of `-s` and `-r`.
fn truncate(args: &[String]) -> Vec<String> {
    let mut files = Vec::new();
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if matches!(arg.as_str(), "-s" | "-r" | "--size" | "--reference") {
            words.next();
        } else if !arg.starts_with('-') {
            files.push(arg.clone());
        }
    }
    files
}

/// The file `cp` writes: its `-t` folder, else its last operand.
fn cp(args: &[String]) -> Vec<String> {
    let mut words = args.iter();
    while let Some(arg) = words.next() {
        if arg == "-t" || arg == "--target-directory" {
            return words.next().cloned().into_iter().collect();
        }
        if let Some(dir) = arg.strip_prefix("--target-directory=") {
            return vec![dir.to_owned()];
        }
    }
    let files = operands(args);
    if files.len() < 2 {
        return Vec::new();
    }
    files.last().cloned().into_iter().collect()
}

/// The files one simple command (`argv`, redirections taken out) writes through its arguments.
fn written_by(argv: &[String], depth: usize) -> Vec<String> {
    let mut start = 0;
    while start < argv.len() {
        let word = argv[start].as_str();
        let name = word.rsplit('/').next().unwrap_or(word);
        if assignment(word) {
            start += 1;
        } else if WRAPPERS.contains(&name) {
            start += 1;
            while argv.get(start).is_some_and(|w| w.starts_with('-') || assignment(w)) {
                start += 1;
            }
        } else {
            break;
        }
    }
    let Some(head) = argv.get(start) else { return Vec::new() };
    let name = head.rsplit('/').next().unwrap_or(head);
    let rest = &argv[start + 1..];
    if WRITE_ALL.contains(&name) {
        return operands(rest);
    }
    match name {
        "sed" => sed(rest),
        "perl" => perl(rest),
        "cp" => cp(rest),
        "truncate" => truncate(rest),
        "dd" => rest.iter().filter_map(|a| a.strip_prefix("of=")).map(str::to_owned).collect(),
        shell if SHELLS.contains(&shell) && depth > 0 => {
            let at =
                rest.iter().position(|a| a.strip_prefix('-').is_some_and(|f| !f.starts_with('-') && f.ends_with('c')));
            at.and_then(|i| rest.get(i + 1)).map_or_else(Vec::new, |inner| scan(inner, depth - 1))
        }
        _ => Vec::new(),
    }
}

/// `target` as seen from the folder the command started in, after `cd here` (empty: no `cd` yet).
fn from(here: &str, target: String) -> String {
    if here.is_empty() || target.starts_with('/') {
        target
    } else {
        format!("{}/{target}", here.trim_end_matches('/'))
    }
}

/// The files `command` writes, `depth` levels of `sh -c` deep, relative to the folder it starts in (a `cd` with
/// one operand moves the later commands of the line).
fn scan(command: &str, depth: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut argv: Vec<String> = Vec::new();
    let mut here = String::new();
    let mut tokens = lex(command).into_iter().chain(std::iter::once(Token::Break));
    while let Some(token) = tokens.next() {
        match token {
            Token::Word(word) => argv.push(word),
            Token::Out => {
                if let Some(Token::Word(file)) = tokens.next() {
                    out.push(from(&here, file));
                }
            }
            Token::Other => {
                let _ = tokens.next();
            }
            Token::Break => {
                if argv.len() == 2 && argv[0] == "cd" {
                    here = from(&here, argv[1].clone());
                } else {
                    out.extend(written_by(&argv, depth).into_iter().map(|t| from(&here, t)));
                }
                argv.clear();
            }
        }
    }
    out
}

/// The files a shell command writes, as written in it (relative to the folder it runs in), without running it.
#[must_use]
pub fn written_files(command: &str) -> Vec<String> {
    scan(command, DEPTH)
}

#[cfg(test)]
mod tests {
    use super::written_files;

    /// No file written.
    const NONE: [&str; 0] = [];

    fn written(command: &str) -> Vec<String> {
        written_files(command)
    }

    #[test]
    fn redirections_name_the_file_written() {
        assert_eq!(written("echo x >> kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("printf 'x' >kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("cmd 2>/tmp/err 1>| out.txt &> all.log"), ["/tmp/err", "out.txt", "all.log"]);
        assert_eq!(written("cat > 'kb/a b.md' <<'EOF'\nx\nEOF"), ["kb/a b.md"]);
        assert_eq!(written("cmd 2>&1 < kb/a.md"), NONE, "a duplicated descriptor and an input name no file");
    }

    #[test]
    fn writing_commands_name_their_operands() {
        assert_eq!(written("tee -a kb/a.md kb/b.md"), ["kb/a.md", "kb/b.md"]);
        assert_eq!(written("sed -i 's/a/b/' kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("sed -i.bak -e 's/a/b/' kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("sed -ni -e p kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("sed 's/a/b/' kb/a.md"), NONE, "sed without -i only reads");
        assert_eq!(written("perl -pi -e 's/a/b/' kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("perl -ne print kb/a.md"), NONE);
        assert_eq!(written("mv kb/a.md kb/b.md"), ["kb/a.md", "kb/b.md"]);
        assert_eq!(written("cp -r notes.md kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("cp -t kb/dir a b"), ["kb/dir"]);
        assert_eq!(written("rm -rf -- kb/.state"), ["kb/.state"]);
        assert_eq!(written("truncate -s 0 kb/a.md"), ["kb/a.md"]);
        assert_eq!(written("dd if=/dev/zero of=kb/a.md bs=1"), ["kb/a.md"]);
        assert_eq!(written("/usr/bin/rm kb/a.md"), ["kb/a.md"]);
    }

    #[test]
    fn wrappers_lists_and_nested_shells_are_followed() {
        assert_eq!(written("cd kb && LANG=C sudo -n rm a.md; echo done"), ["kb/a.md"]);
        assert_eq!(written("cd /w/kb; echo x > ../kb/a.md"), ["/w/kb/../kb/a.md"]);
        assert_eq!(written("cat a | tee b.md > /dev/null"), ["/dev/null", "b.md"]);
        assert_eq!(written("bash -c 'echo x >> kb/a.md'"), ["kb/a.md"]);
        assert_eq!(written("sh -lc \"sed -i s/a/b/ kb/a.md\""), ["kb/a.md"]);
        assert_eq!(written("x=$(rm kb/a.md)"), ["kb/a.md"]);
    }

    #[test]
    fn reads_and_mentions_write_nothing() {
        assert_eq!(written("cat kb/a.md"), NONE);
        assert_eq!(written("rg -n LOAN kb/a.md | head -5"), NONE);
        assert_eq!(written("less kb/a.md"), NONE);
        assert_eq!(written("echo 'never edit kb/a.md by hand' # rm kb/a.md"), NONE);
        assert_eq!(written("echo \"see kb/a.md; rm is not run\""), NONE, "a quoted mention is one word");
        assert_eq!(written("git diff -- kb/a.md"), NONE);
    }
}
