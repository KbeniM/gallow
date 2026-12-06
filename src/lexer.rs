#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Ident(String),
    Keyword(Keyword),
    IntLit(String),
    FloatLit(String),
    StringLit(String),
    StringName(String),
    NodePath(String),
    Annotation(String),
    Newline,
    Indent,
    Dedent,
    LParen,
    RParen,
    LBracket,
    RBracket,
    LBrace,
    RBrace,
    Colon,
    ColonEq,
    Comma,
    Dot,
    Arrow,
    Assign,
    AugAssign(String),
    Eq,
    NotEq,
    Lt,
    Gt,
    LtEq,
    GtEq,
    Plus,
    Minus,
    Star,
    StarStar,
    Slash,
    Percent,
    Amp,
    Pipe,
    Caret,
    Tilde,
    Bang,
    Shl,
    Shr,
    Dollar,
    Semicolon,
    Eof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keyword {
    If,
    Elif,
    Else,
    For,
    While,
    Match,
    When,
    Break,
    Continue,
    Pass,
    Return,
    Class,
    ClassName,
    Extends,
    Is,
    In,
    As,
    SelfKw,
    Super,
    Signal,
    Func,
    Static,
    Const,
    Enum,
    Var,
    Breakpoint,
    Preload,
    Await,
    Yield,
    Assert,
    Void,
    And,
    Or,
    Not,
    True,
    False,
    Null,
    Abstract,
}

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub line: usize,
    pub col: usize,
}

pub fn tokenize(src: &str) -> Vec<Token> {
    let mut tokens = Vec::with_capacity(src.len() / 4);
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut indent_stack: Vec<usize> = vec![0];
    let mut paren_depth: usize = 0;
    let mut at_line_start = true;

    while i < len {
        if at_line_start {
            let mut indent = 0usize;
            let mut j = i;
            let mut c = col;
            while j < len {
                match bytes[j] {
                    b' ' => {
                        indent += 1;
                        j += 1;
                        c += 1;
                    }
                    b'\t' => {
                        indent += 4;
                        j += 1;
                        c += 1;
                    }
                    _ => break,
                }
            }
            if j >= len {
                break;
            }
            if bytes[j] == b'\n' || bytes[j] == b'\r' || bytes[j] == b'#' {
                while j < len && bytes[j] != b'\n' {
                    j += 1;
                }
                if j < len && bytes[j] == b'\n' {
                    j += 1;
                    line += 1;
                    col = 1;
                }
                i = j;
                continue;
            }

            i = j;
            col = c;
            at_line_start = false;

            if paren_depth == 0 {
                let current = *indent_stack.last().unwrap_or(&0);
                if indent > current {
                    indent_stack.push(indent);
                    tokens.push(Token {
                        kind: TokenKind::Indent,
                        line,
                        col: 1,
                    });
                } else if indent < current {
                    while indent_stack.len() > 1
                        && *indent_stack.last().unwrap_or(&0) > indent
                    {
                        indent_stack.pop();
                        tokens.push(Token {
                            kind: TokenKind::Dedent,
                            line,
                            col: 1,
                        });
                    }
                }
            }
        }

        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\r' => {
                i += 1;
                col += 1;
            }
            b'\\' if i + 1 < len && (bytes[i + 1] == b'\n' || bytes[i + 1] == b'\r') => {
                i += 1;
                if i < len && bytes[i] == b'\r' {
                    i += 1;
                }
                if i < len && bytes[i] == b'\n' {
                    i += 1;
                }
                line += 1;
                col = 1;
            }
            b'#' => {
                while i < len && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'\n' => {
                if paren_depth == 0
                    && !matches!(
                        tokens.last().map(|t| &t.kind),
                        None | Some(TokenKind::Newline | TokenKind::Indent | TokenKind::Dedent)
                    )
                {
                    tokens.push(Token {
                        kind: TokenKind::Newline,
                        line,
                        col,
                    });
                }
                i += 1;
                line += 1;
                col = 1;
                at_line_start = true;
            }
            b'"' | b'\'' => {
                let start_line = line;
                let start_col = col;
                let s = read_string(src, &mut i, &mut line, &mut col, false);
                tokens.push(Token {
                    kind: TokenKind::StringLit(s),
                    line: start_line,
                    col: start_col,
                });
            }
            b'r' if i + 1 < len && (bytes[i + 1] == b'"' || bytes[i + 1] == b'\'') => {
                let start_line = line;
                let start_col = col;
                i += 1;
                col += 1;
                let s = read_string(src, &mut i, &mut line, &mut col, true);
                tokens.push(Token {
                    kind: TokenKind::StringLit(s),
                    line: start_line,
                    col: start_col,
                });
            }
            b'&' if i + 1 < len && (bytes[i + 1] == b'"' || bytes[i + 1] == b'\'') => {
                let start_line = line;
                let start_col = col;
                i += 1;
                col += 1;
                let s = read_string(src, &mut i, &mut line, &mut col, false);
                tokens.push(Token {
                    kind: TokenKind::StringName(s),
                    line: start_line,
                    col: start_col,
                });
            }
            b'^' if i + 1 < len && (bytes[i + 1] == b'"' || bytes[i + 1] == b'\'') => {
                let start_line = line;
                let start_col = col;
                i += 1;
                col += 1;
                let s = read_string(src, &mut i, &mut line, &mut col, false);
                tokens.push(Token {
                    kind: TokenKind::NodePath(s),
                    line: start_line,
                    col: start_col,
                });
            }
            b'@' => {
                let start_col = col;
                i += 1;
                col += 1;
                let start = i;
                while i < len && is_ident_continue(bytes[i]) {
                    i += 1;
                    col += 1;
                }
                let name = src[start..i].to_string();
                tokens.push(Token {
                    kind: TokenKind::Annotation(name),
                    line,
                    col: start_col,
                });
            }
            b'$' => {
                let start_col = col;
                i += 1;
                col += 1;
                if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                    let s = read_string(src, &mut i, &mut line, &mut col, false);
                    tokens.push(Token {
                        kind: TokenKind::NodePath(s),
                        line,
                        col: start_col,
                    });
                } else if i < len && (is_ident_start(bytes[i]) || bytes[i] == b'%' || bytes[i] == b'.') {
                    let start = i;
                    while i < len
                        && (is_ident_continue(bytes[i])
                            || bytes[i] == b'/'
                            || bytes[i] == b'%'
                            || bytes[i] == b'.')
                    {
                        if bytes[i] == b'.'
                            && i + 1 < len
                            && bytes[i + 1] != b'.'
                            && bytes[i + 1] != b'/'
                        {
                            break;
                        }
                        i += 1;
                        col += 1;
                    }
                    tokens.push(Token {
                        kind: TokenKind::NodePath(src[start..i].to_string()),
                        line,
                        col: start_col,
                    });
                } else {
                    tokens.push(Token {
                        kind: TokenKind::Dollar,
                        line,
                        col: start_col,
                    });
                }
            }
            b'0'..=b'9' => {
                let start_col = col;
                let start = i;
                let mut is_float = false;
                if b == b'0' && i + 1 < len && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B') {
                    i += 2;
                    col += 2;
                    while i < len && (bytes[i].is_ascii_hexdigit() || bytes[i] == b'_') {
                        i += 1;
                        col += 1;
                    }
                } else {
                    while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                        i += 1;
                        col += 1;
                    }
                    if i < len
                        && bytes[i] == b'.'
                        && i + 1 < len
                        && bytes[i + 1].is_ascii_digit()
                    {
                        is_float = true;
                        i += 1;
                        col += 1;
                        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                            i += 1;
                            col += 1;
                        }
                    }
                    if i < len && matches!(bytes[i], b'e' | b'E') {
                        is_float = true;
                        i += 1;
                        col += 1;
                        if i < len && matches!(bytes[i], b'+' | b'-') {
                            i += 1;
                            col += 1;
                        }
                        while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
                            i += 1;
                            col += 1;
                        }
                    }
                }
                let text = src[start..i].to_string();
                let kind = if is_float {
                    TokenKind::FloatLit(text)
                } else {
                    TokenKind::IntLit(text)
                };
                tokens.push(Token {
                    kind,
                    line,
                    col: start_col,
                });
            }
            _ if is_ident_start(b) => {
                let start_col = col;
                let start = i;
                while i < len && is_ident_continue(bytes[i]) {
                    i += 1;
                    col += 1;
                }
                let word = &src[start..i];
                let kind = match keyword_from_str(word) {
                    Some(kw) => TokenKind::Keyword(kw),
                    None => TokenKind::Ident(word.to_string()),
                };
                tokens.push(Token {
                    kind,
                    line,
                    col: start_col,
                });
            }
            b'(' => {
                paren_depth += 1;
                tokens.push(Token { kind: TokenKind::LParen, line, col });
                i += 1;
                col += 1;
            }
            b')' => {
                paren_depth = paren_depth.saturating_sub(1);
                tokens.push(Token { kind: TokenKind::RParen, line, col });
                i += 1;
                col += 1;
            }
            b'[' => {
                paren_depth += 1;
                tokens.push(Token { kind: TokenKind::LBracket, line, col });
                i += 1;
                col += 1;
            }
            b']' => {
                paren_depth = paren_depth.saturating_sub(1);
                tokens.push(Token { kind: TokenKind::RBracket, line, col });
                i += 1;
                col += 1;
            }
            b'{' => {
                paren_depth += 1;
                tokens.push(Token { kind: TokenKind::LBrace, line, col });
                i += 1;
                col += 1;
            }
            b'}' => {
                paren_depth = paren_depth.saturating_sub(1);
                tokens.push(Token { kind: TokenKind::RBrace, line, col });
                i += 1;
                col += 1;
            }
            b',' => {
                tokens.push(Token { kind: TokenKind::Comma, line, col });
                i += 1;
                col += 1;
            }
            b'.' => {
                tokens.push(Token { kind: TokenKind::Dot, line, col });
                i += 1;
                col += 1;
            }
            b';' => {
                tokens.push(Token { kind: TokenKind::Semicolon, line, col });
                i += 1;
                col += 1;
            }
            b'~' => {
                tokens.push(Token { kind: TokenKind::Tilde, line, col });
                i += 1;
                col += 1;
            }
            b':' => {
                if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::ColonEq, line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Colon, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'=' => {
                if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::Eq, line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Assign, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'!' => {
                if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::NotEq, line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Bang, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'-' => {
                if peek(bytes, i + 1) == Some(b'>') {
                    tokens.push(Token { kind: TokenKind::Arrow, line, col });
                    i += 2;
                    col += 2;
                } else if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("-=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Minus, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'+' => {
                if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("+=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Plus, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'*' => {
                if peek(bytes, i + 1) == Some(b'*') {
                    if peek(bytes, i + 2) == Some(b'=') {
                        tokens.push(Token { kind: TokenKind::AugAssign("**=".into()), line, col });
                        i += 3;
                        col += 3;
                    } else {
                        tokens.push(Token { kind: TokenKind::StarStar, line, col });
                        i += 2;
                        col += 2;
                    }
                } else if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("*=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Star, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'/' => {
                if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("/=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Slash, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'%' => {
                if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("%=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Percent, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'&' => {
                if peek(bytes, i + 1) == Some(b'&') {
                    tokens.push(Token { kind: TokenKind::Keyword(Keyword::And), line, col });
                    i += 2;
                    col += 2;
                } else if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("&=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Amp, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'|' => {
                if peek(bytes, i + 1) == Some(b'|') {
                    tokens.push(Token { kind: TokenKind::Keyword(Keyword::Or), line, col });
                    i += 2;
                    col += 2;
                } else if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("|=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Pipe, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'^' => {
                if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::AugAssign("^=".into()), line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Caret, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'<' => {
                if peek(bytes, i + 1) == Some(b'<') {
                    if peek(bytes, i + 2) == Some(b'=') {
                        tokens.push(Token { kind: TokenKind::AugAssign("<<=".into()), line, col });
                        i += 3;
                        col += 3;
                    } else {
                        tokens.push(Token { kind: TokenKind::Shl, line, col });
                        i += 2;
                        col += 2;
                    }
                } else if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::LtEq, line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Lt, line, col });
                    i += 1;
                    col += 1;
                }
            }
            b'>' => {
                if peek(bytes, i + 1) == Some(b'>') {
                    if peek(bytes, i + 2) == Some(b'=') {
                        tokens.push(Token { kind: TokenKind::AugAssign(">>=".into()), line, col });
                        i += 3;
                        col += 3;
                    } else {
                        tokens.push(Token { kind: TokenKind::Shr, line, col });
                        i += 2;
                        col += 2;
                    }
                } else if peek(bytes, i + 1) == Some(b'=') {
                    tokens.push(Token { kind: TokenKind::GtEq, line, col });
                    i += 2;
                    col += 2;
                } else {
                    tokens.push(Token { kind: TokenKind::Gt, line, col });
                    i += 1;
                    col += 1;
                }
            }
            _ => {
                let ch_len = src[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
                i += ch_len;
                col += 1;
            }
        }
    }

    if !matches!(
        tokens.last().map(|t| &t.kind),
        None | Some(TokenKind::Newline | TokenKind::Dedent)
    ) {
        tokens.push(Token {
            kind: TokenKind::Newline,
            line,
            col,
        });
    }
    while indent_stack.len() > 1 {
        indent_stack.pop();
        tokens.push(Token {
            kind: TokenKind::Dedent,
            line,
            col: 1,
        });
    }
    tokens.push(Token {
        kind: TokenKind::Eof,
        line,
        col,
    });
    tokens
}

fn peek(bytes: &[u8], idx: usize) -> Option<u8> {
    bytes.get(idx).copied()
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn is_ident_continue(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn read_string(
    src: &str,
    i: &mut usize,
    line: &mut usize,
    col: &mut usize,
    raw: bool,
) -> String {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let quote = bytes[*i];
    let triple = *i + 2 < len && bytes[*i + 1] == quote && bytes[*i + 2] == quote;
    if triple {
        *i += 3;
        *col += 3;
    } else {
        *i += 1;
        *col += 1;
    }

    let mut out = String::new();
    while *i < len {
        let b = bytes[*i];
        if !raw && b == b'\\' && *i + 1 < len {
            let next = bytes[*i + 1];
            match next {
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                b'r' => out.push('\r'),
                b'\\' => out.push('\\'),
                b'"' => out.push('"'),
                b'\'' => out.push('\''),
                _ => {
                    out.push('\\');
                    out.push(next as char);
                }
            }
            *i += 2;
            *col += 2;
            continue;
        }
        if triple {
            if b == quote && *i + 2 < len && bytes[*i + 1] == quote && bytes[*i + 2] == quote {
                *i += 3;
                *col += 3;
                break;
            }
        } else if b == quote {
            *i += 1;
            *col += 1;
            break;
        } else if b == b'\n' {
            break;
        }
        let ch = src[*i..].chars().next().unwrap();
        out.push(ch);
        *i += ch.len_utf8();
        if ch == '\n' {
            *line += 1;
            *col = 1;
        } else {
            *col += 1;
        }
    }
    out
}

fn keyword_from_str(s: &str) -> Option<Keyword> {
    Some(match s {
        "if" => Keyword::If,
        "elif" => Keyword::Elif,
        "else" => Keyword::Else,
        "for" => Keyword::For,
        "while" => Keyword::While,
        "match" => Keyword::Match,
        "when" => Keyword::When,
        "break" => Keyword::Break,
        "continue" => Keyword::Continue,
        "pass" => Keyword::Pass,
        "return" => Keyword::Return,
        "class" => Keyword::Class,
        "class_name" => Keyword::ClassName,
        "extends" => Keyword::Extends,
        "is" => Keyword::Is,
        "in" => Keyword::In,
        "as" => Keyword::As,
        "self" => Keyword::SelfKw,
        "super" => Keyword::Super,
        "signal" => Keyword::Signal,
        "func" => Keyword::Func,
        "static" => Keyword::Static,
        "const" => Keyword::Const,
        "enum" => Keyword::Enum,
        "var" => Keyword::Var,
        "breakpoint" => Keyword::Breakpoint,
        "preload" => Keyword::Preload,
        "await" => Keyword::Await,
        "yield" => Keyword::Yield,
        "assert" => Keyword::Assert,
        "void" => Keyword::Void,
        "and" => Keyword::And,
        "or" => Keyword::Or,
        "not" => Keyword::Not,
        "true" => Keyword::True,
        "false" => Keyword::False,
        "null" => Keyword::Null,
        "abstract" => Keyword::Abstract,
        _ => return None,
    })
}
