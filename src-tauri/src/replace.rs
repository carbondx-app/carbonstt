//! Spoken phrases replaced by text: corrections, commands such as "new line", and templates.
//! Rules always run on the whole unmodified transcript, so a phrase may arrive in pieces and
//! text inserted by one rule is never searched by another.

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LineError {
    pub line: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub phrase: String,
    pub text: String,
    pub template: bool,
}

#[derive(Debug, Default)]
pub struct Parsed {
    pub entries: Vec<Entry>,
    pub errors: Vec<LineError>,
    /// From a `start words: a, b` line above the templates. Empty: use the general ones.
    pub start_words: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Correction,
    /// Inserts only punctuation or line breaks, so punctuation the provider put around it goes.
    Command,
    Template,
}

#[derive(Debug)]
struct Rule {
    /// Lower-case words.
    words: Vec<Vec<char>>,
    /// Punctuation is accepted after this many words, for "Template: normal chest".
    loose_after: usize,
    kind: Kind,
    text: String,
}

#[derive(Debug, Default)]
pub struct Rules {
    /// Longest phrase first.
    rules: Vec<Rule>,
}

#[derive(Debug, PartialEq)]
pub struct Applied {
    pub text: String,
    /// Nothing was said except one template.
    pub only_template: bool,
    /// Nothing was said after the last template.
    pub ends_with_template: bool,
}

fn word_list(text: &str) -> Vec<String> {
    text.split(',')
        .map(|w| w.trim().to_string())
        .filter(|w| !w.is_empty())
        .collect()
}

/// The value of a `start words: a, b` line.
fn start_words_line(line: &str) -> Option<&str> {
    let (key, value) = line.split_once(':')?;
    (key.trim().eq_ignore_ascii_case("start words") && !value.contains("=>")).then_some(value)
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('\\') => out.push('\\'),
            Some(other) => out.extend(['\\', other]),
            None => out.push('\\'),
        }
    }
    out
}

pub fn parse(raw: &str) -> Parsed {
    let mut parsed = Parsed::default();
    let mut template: Option<(usize, String, Vec<String>)> = None;
    let finish = |template: Option<(usize, String, Vec<String>)>, parsed: &mut Parsed| {
        let Some((line, name, body)) = template else {
            return;
        };
        let text = body.join("\n").trim_matches('\n').to_string();
        if name.is_empty() {
            return; // Reported at its heading.
        }
        if text.trim().is_empty() {
            parsed.errors.push(LineError {
                line,
                message: format!("Template \"{name}\" has no text"),
            });
            return;
        }
        parsed.entries.push(Entry {
            phrase: name,
            text,
            template: true,
        });
    };
    for (index, full) in raw.trim_start_matches('\u{feff}').lines().enumerate() {
        let number = index + 1;
        let line = full.trim();
        let mut error = |message: &str| {
            parsed.errors.push(LineError {
                line: number,
                message: message.into(),
            })
        };
        if line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            let name = rest.strip_suffix(']').unwrap_or_default().trim().to_string();
            if name.is_empty() {
                error("Write a template name as [name]. Text that starts with [ is written \\[");
            }
            finish(template.take(), &mut parsed);
            template = Some((number, name, Vec::new()));
        } else if let Some((_, _, body)) = &mut template {
            let text = full.trim_end();
            let escaped = text.starts_with("\\[") || text.starts_with("\\#");
            body.push(text[usize::from(escaped)..].to_string());
        } else if let Some(value) = start_words_line(line) {
            parsed.start_words = word_list(value);
        } else if !line.is_empty() {
            match line.split_once("=>") {
                Some((phrase, text)) if !phrase.trim().is_empty() => parsed.entries.push(Entry {
                    phrase: phrase.trim().to_string(),
                    text: unescape(text.trim()),
                    template: false,
                }),
                _ => error("Expected: spoken phrase => replacement"),
            }
        }
    }
    finish(template, &mut parsed);
    parsed
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn words(phrase: &str) -> Vec<Vec<char>> {
    phrase
        .split_whitespace()
        .map(|w| w.chars().map(fold).collect())
        .collect()
}

fn is_mark(c: char) -> bool {
    matches!(c, '.' | ',' | ';' | ':' | '!' | '?')
}

impl Rule {
    /// End of the phrase if it starts at `start`.
    fn match_at(&self, text: &[char], start: usize) -> Option<usize> {
        let mut at = start;
        for (index, word) in self.words.iter().enumerate() {
            if index > 0 {
                let gap = at;
                while text.get(at).is_some_and(|c| {
                    c.is_whitespace() || (index == self.loose_after && (is_mark(*c) || *c == '-'))
                }) {
                    at += 1;
                }
                if at == gap {
                    return None;
                }
            }
            for expected in word {
                if fold(*text.get(at)?) != *expected {
                    return None;
                }
                at += 1;
            }
        }
        let inside_word = |a: Option<&char>, b: Option<&char>| {
            a.is_some_and(|c| c.is_alphanumeric()) && b.is_some_and(|c| c.is_alphanumeric())
        };
        let before = start.checked_sub(1).and_then(|i| text.get(i));
        if inside_word(before, text.get(start)) || inside_word(text.get(at - 1), text.get(at)) {
            return None;
        }
        Some(at)
    }
}

fn trim_spaces(out: &mut String) {
    out.truncate(out.trim_end_matches([' ', '\t']).len());
}

impl Rules {
    /// `files` are `(name, content)` in order of priority. Also returns a warning for each
    /// phrase that an earlier rule already uses. `start_words` are for files without their own.
    pub fn build(files: &[(String, String)], start_words: &str) -> (Self, Vec<String>) {
        let general = word_list(start_words);
        let mut rules: Vec<Rule> = Vec::new();
        let mut warnings = Vec::new();
        for (name, content) in files {
            let parsed = parse(content);
            let starts = if parsed.start_words.is_empty() {
                &general
            } else {
                &parsed.start_words
            };
            for entry in parsed.entries {
                let phrases: Vec<(Vec<Vec<char>>, usize)> = if entry.template {
                    let with_start = |start: &String| {
                        let start = words(start);
                        let loose_after = start.len();
                        ([start, words(&entry.phrase)].concat(), loose_after)
                    };
                    starts.iter().map(with_start).collect()
                } else {
                    vec![(words(&entry.phrase), 0)]
                };
                let kind = if entry.template {
                    Kind::Template
                } else if !entry.text.is_empty() && !entry.text.contains(char::is_alphanumeric) {
                    Kind::Command
                } else {
                    Kind::Correction
                };
                let mut duplicate = false;
                for (words, loose_after) in phrases {
                    if rules.iter().any(|r| r.words == words) {
                        duplicate = true;
                        continue;
                    }
                    rules.push(Rule {
                        words,
                        loose_after,
                        kind,
                        text: entry.text.clone(),
                    });
                }
                if duplicate {
                    warnings.push(format!(
                        "\"{}\" in {name} is not used: the phrase is already defined",
                        entry.phrase
                    ));
                }
            }
        }
        rules.sort_by_key(|r| std::cmp::Reverse(r.words.iter().map(|w| w.len() + 1).sum::<usize>()));
        (Self { rules }, warnings)
    }

    pub fn apply(&self, text: &str) -> Applied {
        if self.rules.is_empty() {
            return Applied {
                text: text.to_string(),
                only_template: false,
                ends_with_template: false,
            };
        }
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let (mut templates, mut other_text, mut ends_with_template) = (0, false, false);
        let mut at = 0;
        while at < chars.len() {
            let found = self
                .rules
                .iter()
                .find_map(|rule| rule.match_at(&chars, at).map(|end| (rule, end)));
            let Some((rule, end)) = found else {
                if !chars[at].is_whitespace() && !is_mark(chars[at]) {
                    other_text = true;
                    ends_with_template = false;
                }
                out.push(chars[at]);
                at += 1;
                continue;
            };
            at = end;
            ends_with_template = rule.kind == Kind::Template;
            if rule.kind == Kind::Correction {
                other_text = true;
                out.push_str(&rule.text);
                if rule.text.is_empty() {
                    while chars.get(at).is_some_and(|c| *c == ' ') {
                        at += 1;
                    }
                }
                continue;
            }
            let first = rule.text.chars().next().unwrap_or(' ');
            let last = rule.text.chars().last().unwrap_or(' ');
            if rule.kind == Kind::Template {
                templates += 1;
            } else {
                other_text = true;
            }
            if is_mark(first) {
                // "Findings, colon" or "Findings. Colon" both mean "Findings:".
                trim_spaces(&mut out);
                out.truncate(out.trim_end_matches(is_mark).len());
            } else if first == '\n' || first == ')' {
                trim_spaces(&mut out);
                out.truncate(out.trim_end_matches(',').len());
            }
            out.push_str(&rule.text);
            while chars.get(at).is_some_and(|c| is_mark(*c)) {
                at += 1;
            }
            if matches!(last, '\n' | '(') {
                while chars.get(at).is_some_and(|c| matches!(c, ' ' | '\t')) {
                    at += 1;
                }
            }
        }
        Applied {
            text: out,
            only_template: templates == 1 && !other_text,
            ends_with_template,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# Comment\nmillimetres => mm\nT2 flare => T2 FLAIR\nflare => x\nnew line => \\n\nnew paragraph => \\n\\n\ncolon => :\num =>\n\n[normal chest]\nLungs are clear.\n# not inserted\nNo effusion.\n\n[normal chest CT]\nCT text\n\n[krūtinė]\n\\[x] Švaru\n";

    fn rules() -> Rules {
        let (rules, warnings) =
            Rules::build(&[("a.txt".into(), FILE.into())], "šablonas, template");
        assert!(warnings.is_empty());
        rules
    }

    fn apply(text: &str) -> String {
        rules().apply(text).text
    }

    #[test]
    fn corrections_match_whole_words_and_keep_punctuation() {
        assert_eq!(apply("5 Millimetres, wide"), "5 mm, wide");
        assert_eq!(apply("millimetresx amillimetres"), "millimetresx amillimetres");
        assert_eq!(apply("on t2  flare."), "on T2 FLAIR.");
        assert_eq!(apply("a um b"), "a b");
    }

    #[test]
    fn commands_absorb_punctuation() {
        assert_eq!(apply("Chest. New line. Lungs"), "Chest.\nLungs");
        assert_eq!(apply("Chest, new line, lungs"), "Chest\nlungs");
        assert_eq!(apply("One. New paragraph. Two"), "One.\n\nTwo");
        assert_eq!(apply("Findings, colon. Clear"), "Findings: Clear");
        assert_eq!(apply("end new line"), "end\n");
        assert_eq!(apply("semicolon"), "semicolon");
    }

    #[test]
    fn templates_need_the_start_word_and_the_longest_name_wins() {
        let chest = "Lungs are clear.\nNo effusion.";
        assert_eq!(apply("Template: normal chest."), chest);
        assert_eq!(apply("ŠABLONAS, Normal Chest"), chest);
        assert_eq!(apply("template normal chest CT"), "CT text");
        assert_eq!(apply("šablonas KRŪTINĖ"), "[x] Švaru");
        assert_eq!(apply("normal chest"), "normal chest");
        assert_eq!(apply("template unknown"), "template unknown");
        assert_eq!(apply("Hello. Template normal chest. Bye"), format!("Hello. {chest} Bye"));
    }

    #[test]
    fn knows_when_only_a_template_was_said() {
        let only = |t: &str| rules().apply(t).only_template;
        assert!(only("Template normal chest."));
        assert!(!only("Hello template normal chest"));
        assert!(!only("Template normal chest and more"));
        assert!(!only("template normal chest template krūtinė"));
        assert!(!only("new line"));
        assert!(!only(""));
    }

    #[test]
    fn knows_when_a_template_was_said_last() {
        let last = |t: &str| rules().apply(t).ends_with_template;
        assert!(last("Template normal chest."));
        assert!(last("Hello. Template normal chest. "));
        assert!(!last("Hello template normal chest and more"));
        assert!(!last("template normal chest new line"));
        assert!(!last("template normal chest millimetres"));
        assert!(!last("Hello"));
        assert!(!last(""));
    }

    #[test]
    fn inserted_text_is_not_searched_again() {
        let file = "a => b\nb => a\n".to_string();
        let (rules, _) = Rules::build(&[("f".into(), file)], "");
        assert_eq!(rules.apply("a b").text, "b a");
    }

    #[test]
    fn first_file_wins_with_a_warning() {
        let files = [("1".into(), "x => one".into()), ("2".into(), "X => two".into())];
        let (rules, warnings) = Rules::build(&files, "");
        assert_eq!(rules.apply("x").text, "one");
        assert_eq!(warnings.len(), 1);
    }

    #[test]
    fn a_file_can_have_its_own_start_words() {
        let files = [
            ("lt".into(), "# LT\nStart words: šablonas, šabloną\n[chest]\nLT text\n".into()),
            ("en".into(), "start words: macro\n[chest]\nEN text\nstart words: kept".into()),
            ("other".into(), "[head]\nHead text".into()),
        ];
        let (rules, warnings) = Rules::build(&files, "template");
        // The same name in two files does not clash.
        assert!(warnings.is_empty());
        assert_eq!(rules.apply("šabloną chest").text, "LT text");
        assert_eq!(rules.apply("Macro, chest").text, "EN text\nstart words: kept");
        assert_eq!(rules.apply("template chest").text, "template chest");
        assert_eq!(rules.apply("template head").text, "Head text");
        assert_eq!(rules.apply("macro head").text, "macro head");
    }

    #[test]
    fn blank_start_words_mean_the_general_ones() {
        let files = [("a".into(), "start words: ,\n[head]\nHead text".into())];
        assert_eq!(Rules::build(&files, "template").0.apply("template head").text, "Head text");
    }

    #[test]
    fn reports_invalid_lines() {
        let parsed = parse("ok => 1\nbroken\n=> x\n[open\ntext\n[empty]\n\n[good]\nbody");
        let lines: Vec<usize> = parsed.errors.iter().map(|e| e.line).collect();
        assert_eq!(lines, [2, 3, 4, 6]);
        assert_eq!(parsed.entries.len(), 2);
    }

    #[test]
    fn shipped_files_are_valid() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../replacements");
        let mut files = Vec::new();
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let raw = std::fs::read_to_string(entry.path()).unwrap();
            let parsed = parse(&raw);
            assert!(parsed.errors.is_empty(), "{:?}: {:?}", entry.path(), parsed.errors);
            assert!(!parsed.entries.is_empty());
            files.push((entry.file_name().to_string_lossy().into_owned(), raw));
        }
        assert_eq!(files.len(), 4);
        let (rules, warnings) = Rules::build(&files, "template");
        assert_eq!(warnings, Vec::<String>::new());
        // The phrases that the first setup and the examples suggest.
        assert!(rules.apply("Template new email.").text.starts_with("Hello,\n\nThank you"));
        assert!(rules.apply("Šablonas naujas laiškas.").text.starts_with("Laba diena,\n\ndėkoju"));
    }
}
