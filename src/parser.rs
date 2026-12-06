use rustc_hash::FxHashSet;
use serde::Serialize;

use crate::lexer::{Keyword, Token, TokenKind, tokenize};
use crate::project::res_to_rel;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SymbolKind {
    Function,
    Var,
    ExportVar,
    Const,
    Signal,
    Enum,
    InnerClass,
}

#[derive(Debug, Clone)]
pub struct SymbolDecl {
    pub name: String,
    pub kind: SymbolKind,
    pub line: usize,
    pub end_line: usize,
    pub is_static: bool,
    pub is_export: bool,
    pub is_onready: bool,
    pub is_private: bool,
    pub owner_class: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FunctionMetrics {
    pub name: String,
    pub owner_class: Option<String>,
    pub line: usize,
    pub end_line: usize,
    pub lines: usize,
    pub params: usize,
    pub cyclomatic: usize,
    pub cognitive: usize,
    pub max_nesting: usize,
    pub is_static: bool,
    pub calls_super: bool,
}

#[derive(Debug, Clone)]
pub enum ExtendsTarget {
    ClassName(String),
    ScriptPath(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResRefKind {
    Preload,
    Load,
    Extends,
    StringLiteral,
    UidLiteral,
}

#[derive(Debug, Clone)]
pub struct ResRef {
    pub raw: String,
    pub rel_path: Option<String>,
    pub is_uid: bool,
    pub kind: ResRefKind,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct DynamicPathPattern {
    pub prefix: String,
    pub suffix: Option<String>,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct RefHit {
    pub name: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub struct ParsedScript {
    pub file: String,
    pub class_name: Option<(String, usize)>,
    pub extends: Option<(ExtendsTarget, usize)>,
    pub is_tool: bool,
    pub line_count: usize,
    pub code_lines: usize,
    pub tokens: Vec<Token>,
    pub decls: Vec<SymbolDecl>,
    pub functions: Vec<FunctionMetrics>,
    pub res_refs: Vec<ResRef>,
    pub dynamic_patterns: Vec<DynamicPathPattern>,
    pub ident_refs: FxHashSet<String>,
    pub member_refs: FxHashSet<String>,
    pub call_refs: FxHashSet<String>,
    pub string_symbol_refs: FxHashSet<String>,
    pub root_node_refs: FxHashSet<String>,
    pub self_refs: FxHashSet<String>,
    pub ref_hits: Vec<RefHit>,
}

pub fn parse_gdscript(file: &str, src: &str) -> ParsedScript {
    let tokens = tokenize(src);
    let line_count = src.lines().count();
    let code_lines = src
        .lines()
        .filter(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#')
        })
        .count();

    let mut script = ParsedScript {
        file: file.to_string(),
        class_name: None,
        extends: None,
        is_tool: false,
        line_count,
        code_lines,
        tokens,
        decls: Vec::new(),
        functions: Vec::new(),
        res_refs: Vec::new(),
        dynamic_patterns: Vec::new(),
        ident_refs: FxHashSet::default(),
        member_refs: FxHashSet::default(),
        call_refs: FxHashSet::default(),
        string_symbol_refs: FxHashSet::default(),
        root_node_refs: FxHashSet::default(),
        self_refs: FxHashSet::default(),
        ref_hits: Vec::new(),
    };

    let tokens = script.tokens.clone();
    let mut p = Parser {
        tokens: &tokens,
        pos: 0,
        script: &mut script,
        owner_class: None,
    };
    p.parse_block(0);

    script
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
    script: &'a mut ParsedScript,
    owner_class: Option<String>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> &'a Token {
        self.tokens
            .get(self.pos)
            .unwrap_or_else(|| self.tokens.last().unwrap())
    }

    fn peek_at(&self, offset: usize) -> Option<&'a Token> {
        self.tokens.get(self.pos + offset)
    }

    fn bump(&mut self) -> &'a Token {
        let tok = self.peek();
        if self.pos + 1 < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek().kind, TokenKind::Eof)
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek().kind, TokenKind::Newline | TokenKind::Semicolon) {
            self.bump();
        }
    }

    fn parse_block(&mut self, class_depth: usize) {
        let mut pending_annotations: Vec<String> = Vec::new();
        let mut pending_static = false;

        while !self.at_eof() {
            self.skip_newlines();
            if self.at_eof() {
                break;
            }
            if matches!(self.peek().kind, TokenKind::Dedent) {
                if class_depth > 0 {
                    self.bump();
                    break;
                } else {
                    self.bump();
                    continue;
                }
            }

            if let TokenKind::Annotation(name) = &self.peek().kind {
                let ann = name.clone();
                if ann == "tool" && class_depth == 0 {
                    self.script.is_tool = true;
                }
                pending_annotations.push(ann);
                self.bump();
                if matches!(self.peek().kind, TokenKind::LParen) {
                    self.scan_balanced_parens(true);
                }
                continue;
            }

            if matches!(self.peek().kind, TokenKind::Keyword(Keyword::Static)) {
                pending_static = true;
                self.bump();
                continue;
            }

            if matches!(self.peek().kind, TokenKind::Keyword(Keyword::Abstract)) {
                self.bump();
                continue;
            }

            match &self.peek().kind {
                TokenKind::Keyword(Keyword::ClassName) => {
                    let line = self.peek().line;
                    self.bump();
                    if let TokenKind::Ident(name) = &self.peek().kind {
                        if class_depth == 0 {
                            self.script.class_name = Some((name.clone(), line));
                        }
                        self.bump();
                    }
                    self.scan_rest_of_line();
                    pending_annotations.clear();
                    pending_static = false;
                }
                TokenKind::Keyword(Keyword::Extends) => {
                    let line = self.peek().line;
                    self.bump();
                    match &self.peek().kind {
                        TokenKind::StringLit(s) => {
                            let raw = s.clone();
                            let rel = res_to_rel(&raw);
                            if class_depth == 0 {
                                self.script.extends =
                                    Some((ExtendsTarget::ScriptPath(raw.clone()), line));
                            }
                            self.script.res_refs.push(ResRef {
                                is_uid: raw.starts_with("uid://"),
                                raw,
                                rel_path: rel,
                                kind: ResRefKind::Extends,
                                line,
                            });
                            self.bump();
                        }
                        TokenKind::Ident(name) => {
                            let mut full = name.clone();
                            self.script.ident_refs.insert(name.clone());
                            self.script.ref_hits.push(RefHit {
                                name: name.clone(),
                                line,
                            });
                            self.bump();
                            while matches!(self.peek().kind, TokenKind::Dot) {
                                self.bump();
                                if let TokenKind::Ident(sub) = &self.peek().kind {
                                    full.push('.');
                                    full.push_str(sub);
                                    self.script.member_refs.insert(sub.clone());
                                    self.bump();
                                }
                            }
                            if class_depth == 0 {
                                self.script.extends =
                                    Some((ExtendsTarget::ClassName(full), line));
                            }
                        }
                        _ => {}
                    }
                    self.scan_rest_of_line();
                    pending_annotations.clear();
                    pending_static = false;
                }
                TokenKind::Keyword(Keyword::Signal) => {
                    let line = self.peek().line;
                    self.bump();
                    if let TokenKind::Ident(name) = &self.peek().kind {
                        let sym = name.clone();
                        self.script.decls.push(SymbolDecl {
                            is_private: sym.starts_with('_'),
                            name: sym,
                            kind: SymbolKind::Signal,
                            line,
                            end_line: line,
                            is_static: false,
                            is_export: false,
                            is_onready: false,
                            owner_class: self.owner_class.clone(),
                        });
                        self.bump();
                    }
                    self.scan_rest_of_line();
                    pending_annotations.clear();
                    pending_static = false;
                }
                TokenKind::Keyword(Keyword::Const) => {
                    let line = self.peek().line;
                    self.bump();
                    if let TokenKind::Ident(name) = &self.peek().kind {
                        let sym = name.clone();
                        self.script.decls.push(SymbolDecl {
                            is_private: sym.starts_with('_'),
                            name: sym,
                            kind: SymbolKind::Const,
                            line,
                            end_line: line,
                            is_static: true,
                            is_export: false,
                            is_onready: false,
                            owner_class: self.owner_class.clone(),
                        });
                        self.bump();
                    }
                    self.scan_rest_of_line();
                    pending_annotations.clear();
                    pending_static = false;
                }
                TokenKind::Keyword(Keyword::Enum) => {
                    let line = self.peek().line;
                    self.bump();
                    if let TokenKind::Ident(name) = &self.peek().kind {
                        let sym = name.clone();
                        self.script.decls.push(SymbolDecl {
                            is_private: sym.starts_with('_'),
                            name: sym,
                            kind: SymbolKind::Enum,
                            line,
                            end_line: line,
                            is_static: true,
                            is_export: false,
                            is_onready: false,
                            owner_class: self.owner_class.clone(),
                        });
                        self.bump();
                    }
                    self.scan_enum_body();
                    pending_annotations.clear();
                    pending_static = false;
                }
                TokenKind::Keyword(Keyword::Var) => {
                    let line = self.peek().line;
                    let is_export = pending_annotations
                        .iter()
                        .any(|a| a == "export" || a.starts_with("export_"));
                    let is_onready = pending_annotations.iter().any(|a| a == "onready");
                    self.bump();
                    let var_name = if let TokenKind::Ident(name) = &self.peek().kind {
                        let s = name.clone();
                        self.bump();
                        Some(s)
                    } else {
                        None
                    };
                    let end_line = self.scan_var_decl_tail();
                    if let Some(sym) = var_name {
                        self.script.decls.push(SymbolDecl {
                            is_private: sym.starts_with('_'),
                            name: sym,
                            kind: if is_export {
                                SymbolKind::ExportVar
                            } else {
                                SymbolKind::Var
                            },
                            line,
                            end_line,
                            is_static: pending_static,
                            is_export,
                            is_onready,
                            owner_class: self.owner_class.clone(),
                        });
                    }
                    pending_annotations.clear();
                    pending_static = false;
                }
                TokenKind::Keyword(Keyword::Func) => {
                    self.parse_function(pending_static);
                    pending_annotations.clear();
                    pending_static = false;
                }
                TokenKind::Keyword(Keyword::Class) => {
                    let line = self.peek().line;
                    self.bump();
                    let name = if let TokenKind::Ident(n) = &self.peek().kind {
                        let s = n.clone();
                        self.bump();
                        s
                    } else {
                        String::new()
                    };
                    self.scan_rest_of_line();
                    self.skip_newlines();
                    let prev_owner = self.owner_class.clone();
                    if !name.is_empty() {
                        self.owner_class = Some(name.clone());
                    }
                    let start_pos = self.pos;
                    if matches!(self.peek().kind, TokenKind::Indent) {
                        self.bump();
                        self.parse_block(class_depth + 1);
                    }
                    let end_line = self
                        .tokens
                        .get(self.pos.saturating_sub(1).max(start_pos))
                        .map(|t| t.line)
                        .unwrap_or(line);
                    self.owner_class = prev_owner;
                    if !name.is_empty() {
                        self.script.decls.push(SymbolDecl {
                            is_private: name.starts_with('_'),
                            name,
                            kind: SymbolKind::InnerClass,
                            line,
                            end_line,
                            is_static: false,
                            is_export: false,
                            is_onready: false,
                            owner_class: self.owner_class.clone(),
                        });
                    }
                    pending_annotations.clear();
                    pending_static = false;
                }
                _ => {
                    self.scan_rest_of_line();
                    pending_annotations.clear();
                    pending_static = false;
                }
            }
        }
    }

    fn scan_enum_body(&mut self) {
        while !self.at_eof() {
            match &self.peek().kind {
                TokenKind::LBrace => {
                    let mut depth = 0usize;
                    while !self.at_eof() {
                        match &self.peek().kind {
                            TokenKind::LBrace => {
                                depth += 1;
                                self.bump();
                            }
                            TokenKind::RBrace => {
                                depth = depth.saturating_sub(1);
                                self.bump();
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {
                                self.inspect_expr_token();
                            }
                        }
                    }
                    break;
                }
                TokenKind::Newline | TokenKind::Dedent => break,
                _ => {
                    self.bump();
                }
            }
        }
    }

    fn scan_var_decl_tail(&mut self) -> usize {
        let mut end_line = self.peek().line;
        while !self.at_eof() {
            if matches!(self.peek().kind, TokenKind::Newline | TokenKind::Dedent) {
                break;
            }
            if matches!(self.peek().kind, TokenKind::Colon)
                && matches!(
                    self.peek_at(1).map(|t| &t.kind),
                    Some(TokenKind::Newline)
                )
                && matches!(self.peek_at(2).map(|t| &t.kind), Some(TokenKind::Indent))
            {
                self.bump();
                self.bump();
                self.bump();
                let mut depth = 1usize;
                while !self.at_eof() && depth > 0 {
                    match self.peek().kind {
                        TokenKind::Indent => {
                            depth += 1;
                            self.bump();
                        }
                        TokenKind::Dedent => {
                            depth -= 1;
                            self.bump();
                        }
                        _ => {
                            end_line = self.peek().line;
                            self.inspect_expr_token();
                        }
                    }
                }
                return end_line;
            }
            end_line = self.peek().line;
            self.inspect_expr_token();
        }
        end_line
    }

    fn parse_function(&mut self, is_static: bool) {
        let start_line = self.peek().line;
        self.bump();

        let func_name = match &self.peek().kind {
            TokenKind::Ident(n) => {
                let s = n.clone();
                self.bump();
                s
            }
            _ => return,
        };

        let mut params_count = 0usize;
        if matches!(self.peek().kind, TokenKind::LParen) {
            self.bump();
            let mut paren_depth = 1usize;
            let mut expect_param_name = true;
            while !self.at_eof() && paren_depth > 0 {
                match &self.peek().kind {
                    TokenKind::LParen => {
                        paren_depth += 1;
                        self.bump();
                    }
                    TokenKind::RParen => {
                        paren_depth -= 1;
                        self.bump();
                    }
                    TokenKind::Comma if paren_depth == 1 => {
                        expect_param_name = true;
                        self.bump();
                    }
                    TokenKind::Ident(_) if paren_depth == 1 && expect_param_name => {
                        params_count += 1;
                        expect_param_name = false;
                        self.bump();
                    }
                    _ => {
                        self.inspect_expr_token();
                    }
                }
            }
        }

        let mut body_on_same_line = false;
        while !self.at_eof() {
            match &self.peek().kind {
                TokenKind::Colon => {
                    self.bump();
                    if !matches!(
                        self.peek().kind,
                        TokenKind::Newline | TokenKind::Eof | TokenKind::Dedent
                    ) {
                        body_on_same_line = true;
                    }
                    break;
                }
                TokenKind::Newline | TokenKind::Eof => break,
                _ => {
                    self.inspect_expr_token();
                }
            }
        }

        let mut cyclomatic = 1usize;
        let mut cognitive = 0usize;
        let mut max_nesting = 0usize;
        let mut calls_super = false;
        let mut end_line = start_line;

        if body_on_same_line {
            let mut ctx = ComplexityState::new(&func_name);
            while !self.at_eof()
                && !matches!(self.peek().kind, TokenKind::Newline | TokenKind::Dedent)
            {
                end_line = self.peek().line;
                self.scan_body_token(&mut ctx, 0);
            }
            cyclomatic += ctx.cyclomatic_delta;
            cognitive += ctx.cognitive;
            max_nesting = ctx.max_nesting;
            calls_super = ctx.calls_super;
        } else {
            self.skip_newlines();
            if matches!(self.peek().kind, TokenKind::Indent) {
                self.bump();
                let mut ctx = ComplexityState::new(&func_name);
                let mut indent_depth = 1usize;
                let mut block_stack: Vec<BlockKind> = Vec::new();
                let mut line_start = true;
                let mut pending_block: Option<BlockKind> = None;

                while !self.at_eof() && indent_depth > 0 {
                    match &self.peek().kind {
                        TokenKind::Indent => {
                            indent_depth += 1;
                            let kind = pending_block.take().unwrap_or(BlockKind::Other);
                            block_stack.push(kind);
                            let nesting = count_nesting(&block_stack);
                            if nesting > ctx.max_nesting {
                                ctx.max_nesting = nesting;
                            }
                            self.bump();
                            line_start = true;
                        }
                        TokenKind::Dedent => {
                            indent_depth -= 1;
                            block_stack.pop();
                            pending_block = None;
                            self.bump();
                            line_start = true;
                        }
                        TokenKind::Newline => {
                            ctx.last_bool_op = None;
                            self.bump();
                            line_start = true;
                        }
                        _ => {
                            end_line = self.peek().line;
                            let nesting = count_nesting(&block_stack);
                            if line_start {
                                let in_match = matches!(block_stack.last(), Some(BlockKind::Match));
                                match &self.peek().kind {
                                    TokenKind::Keyword(Keyword::If) => {
                                        ctx.cyclomatic_delta += 1;
                                        ctx.cognitive += 1 + nesting;
                                        pending_block = Some(BlockKind::Control);
                                        line_start = false;
                                        self.bump();
                                        continue;
                                    }
                                    TokenKind::Keyword(Keyword::Elif) => {
                                        ctx.cyclomatic_delta += 1;
                                        ctx.cognitive += 1;
                                        pending_block = Some(BlockKind::Control);
                                        line_start = false;
                                        self.bump();
                                        continue;
                                    }
                                    TokenKind::Keyword(Keyword::Else) => {
                                        ctx.cognitive += 1;
                                        pending_block = Some(BlockKind::Control);
                                        line_start = false;
                                        self.bump();
                                        continue;
                                    }
                                    TokenKind::Keyword(Keyword::For | Keyword::While) => {
                                        ctx.cyclomatic_delta += 1;
                                        ctx.cognitive += 1 + nesting;
                                        pending_block = Some(BlockKind::Control);
                                        line_start = false;
                                        self.bump();
                                        continue;
                                    }
                                    TokenKind::Keyword(Keyword::Match) => {
                                        ctx.cognitive += 1 + nesting;
                                        pending_block = Some(BlockKind::Match);
                                        line_start = false;
                                        self.bump();
                                        continue;
                                    }
                                    _ if in_match => {
                                        ctx.cyclomatic_delta += 1;
                                        pending_block = Some(BlockKind::MatchArm);
                                    }
                                    _ => {}
                                }
                                line_start = false;
                            } else if matches!(self.peek().kind, TokenKind::Keyword(Keyword::Func))
                            {
                                ctx.cognitive += 1 + nesting;
                                pending_block = Some(BlockKind::Lambda);
                            }

                            self.scan_body_token(&mut ctx, nesting);
                        }
                    }
                }
                cyclomatic += ctx.cyclomatic_delta;
                cognitive += ctx.cognitive;
                max_nesting = ctx.max_nesting;
                calls_super = ctx.calls_super;
            }
        }

        let lines = end_line.saturating_sub(start_line) + 1;
        self.script.decls.push(SymbolDecl {
            is_private: func_name.starts_with('_'),
            name: func_name.clone(),
            kind: SymbolKind::Function,
            line: start_line,
            end_line,
            is_static,
            is_export: false,
            is_onready: false,
            owner_class: self.owner_class.clone(),
        });
        self.script.functions.push(FunctionMetrics {
            name: func_name,
            owner_class: self.owner_class.clone(),
            line: start_line,
            end_line,
            lines,
            params: params_count,
            cyclomatic,
            cognitive,
            max_nesting,
            is_static,
            calls_super,
        });
    }

    fn scan_body_token(&mut self, ctx: &mut ComplexityState<'_>, nesting: usize) {
        match &self.peek().kind {
            TokenKind::Keyword(Keyword::If) => {
                ctx.cyclomatic_delta += 1;
                ctx.cognitive += 1 + nesting;
                self.bump();
            }
            TokenKind::Keyword(Keyword::When) => {
                ctx.cyclomatic_delta += 1;
                self.bump();
            }
            TokenKind::Keyword(Keyword::And) => {
                ctx.cyclomatic_delta += 1;
                if ctx.last_bool_op != Some(Keyword::And) {
                    ctx.cognitive += 1;
                    ctx.last_bool_op = Some(Keyword::And);
                }
                self.bump();
            }
            TokenKind::Keyword(Keyword::Or) => {
                ctx.cyclomatic_delta += 1;
                if ctx.last_bool_op != Some(Keyword::Or) {
                    ctx.cognitive += 1;
                    ctx.last_bool_op = Some(Keyword::Or);
                }
                self.bump();
            }
            TokenKind::Keyword(Keyword::Super) => {
                ctx.calls_super = true;
                self.bump();
                if matches!(self.peek().kind, TokenKind::Dot) {
                    self.bump();
                    if let TokenKind::Ident(m) = &self.peek().kind {
                        self.script.member_refs.insert(m.clone());
                        self.script.call_refs.insert(m.clone());
                        self.script.self_refs.insert(m.clone());
                        self.bump();
                    }
                }
            }
            TokenKind::Ident(id)
                if id == ctx.func_name
                    && matches!(self.peek_at(1).map(|t| &t.kind), Some(TokenKind::LParen)) =>
            {
                ctx.cognitive += 1;
                self.inspect_expr_token();
            }
            _ => {
                self.inspect_expr_token();
            }
        }
    }

    fn scan_rest_of_line(&mut self) {
        while !self.at_eof()
            && !matches!(self.peek().kind, TokenKind::Newline | TokenKind::Dedent)
        {
            self.inspect_expr_token();
        }
    }

    fn scan_balanced_parens(&mut self, record_refs: bool) {
        if !matches!(self.peek().kind, TokenKind::LParen) {
            return;
        }
        let mut depth = 0usize;
        while !self.at_eof() {
            match self.peek().kind {
                TokenKind::LParen => {
                    depth += 1;
                    self.bump();
                }
                TokenKind::RParen => {
                    depth = depth.saturating_sub(1);
                    self.bump();
                    if depth == 0 {
                        break;
                    }
                }
                _ => {
                    if record_refs {
                        self.inspect_expr_token();
                    } else {
                        self.bump();
                    }
                }
            }
        }
    }

    fn inspect_expr_token(&mut self) {
        let tok = self.peek().clone();
        match tok.kind {
            TokenKind::Keyword(Keyword::Preload) => {
                self.bump();
                if matches!(self.peek().kind, TokenKind::LParen) {
                    self.bump();
                    if let TokenKind::StringLit(s) = &self.peek().kind {
                        self.record_res_or_dynamic(s, ResRefKind::Preload, tok.line, false);
                        self.bump();
                    }
                }
            }
            TokenKind::Dot => {
                self.bump();
                if let TokenKind::Ident(member) = &self.peek().kind {
                    let member = member.clone();
                    let line = self.peek().line;
                    self.script.member_refs.insert(member.clone());
                    self.script.self_refs.insert(member.clone());
                    self.script.ref_hits.push(RefHit {
                        name: member.clone(),
                        line,
                    });
                    self.bump();
                    if matches!(self.peek().kind, TokenKind::LParen) {
                        self.script.call_refs.insert(member.clone());
                        self.inspect_call_args(&member, line);
                    }
                }
            }
            TokenKind::Ident(ident) => {
                let line = tok.line;
                self.script.ident_refs.insert(ident.clone());
                self.script.self_refs.insert(ident.clone());
                self.script.ref_hits.push(RefHit {
                    name: ident.clone(),
                    line,
                });
                self.bump();
                if matches!(self.peek().kind, TokenKind::LParen) {
                    self.script.call_refs.insert(ident.clone());
                    self.inspect_call_args(&ident, line);
                }
            }
            TokenKind::StringLit(s) => {
                let line = tok.line;
                self.bump();
                let is_concat_or_fmt = matches!(
                    self.peek().kind,
                    TokenKind::Plus | TokenKind::Percent
                );
                if s.starts_with("res://") || s.starts_with("uid://") {
                    let kind = if s.starts_with("uid://") {
                        ResRefKind::UidLiteral
                    } else {
                        ResRefKind::StringLiteral
                    };
                    self.record_res_or_dynamic(&s, kind, line, is_concat_or_fmt);
                } else if let Some(rest) = s.strip_prefix("/root/") {
                    if let Some(root_name) = rest.split('/').next()
                        && !root_name.is_empty()
                    {
                        self.script.root_node_refs.insert(root_name.to_string());
                        self.script.ref_hits.push(RefHit {
                            name: root_name.to_string(),
                            line,
                        });
                    }
                }
            }
            TokenKind::NodePath(np) => {
                let line = tok.line;
                if let Some(rest) = np.strip_prefix("/root/")
                    && let Some(root_name) = rest.split('/').next()
                    && !root_name.is_empty()
                {
                    self.script.root_node_refs.insert(root_name.to_string());
                    self.script.ref_hits.push(RefHit {
                        name: root_name.to_string(),
                        line,
                    });
                }
                self.bump();
            }
            TokenKind::StringName(sn) => {
                if is_ident_str(&sn) {
                    self.script.string_symbol_refs.insert(sn);
                }
                self.bump();
            }
            _ => {
                self.bump();
            }
        }
    }

    fn inspect_call_args(&mut self, callee: &str, call_line: usize) {
        if !matches!(self.peek().kind, TokenKind::LParen) {
            return;
        }
        let string_arg_mode = match callee {
            "load" | "load_threaded_request" | "load_threaded_get" => StringArgMode::Resource,
            "open" | "dir_exists" => StringArgMode::DirAccess,
            "call" | "call_deferred" | "call_thread_safe" | "call_group" | "call_group_flags"
            | "rpc" | "rpc_id" | "has_method" | "emit_signal" | "connect" | "disconnect"
            | "is_connected" | "has_signal" | "Callable" | "set" | "get" | "set_deferred"
            | "tween_property" | "notify_property_list_changed" | "bind" => {
                StringArgMode::SymbolName
            }
            _ => StringArgMode::None,
        };

        if string_arg_mode == StringArgMode::None {
            return;
        }

        let mut scan_pos = self.pos + 1;
        let mut depth = 1usize;
        while scan_pos < self.tokens.len() && depth > 0 {
            match &self.tokens[scan_pos].kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                TokenKind::StringLit(s) | TokenKind::StringName(s) if depth == 1 => {
                    match string_arg_mode {
                        StringArgMode::Resource => {
                            let next_is_dyn = matches!(
                                self.tokens.get(scan_pos + 1).map(|t| &t.kind),
                                Some(TokenKind::Plus | TokenKind::Percent)
                            );
                            if s.starts_with("res://") || s.starts_with("uid://") {
                                self.record_res_or_dynamic(
                                    s,
                                    ResRefKind::Load,
                                    call_line,
                                    next_is_dyn,
                                );
                            }
                        }
                        StringArgMode::DirAccess => {
                            if let Some(rel) = res_to_rel(s) {
                                let prefix = if rel.ends_with('/') {
                                    rel
                                } else {
                                    format!("{rel}/")
                                };
                                self.script.dynamic_patterns.push(DynamicPathPattern {
                                    prefix,
                                    suffix: None,
                                    line: call_line,
                                });
                            }
                        }
                        StringArgMode::SymbolName => {
                            let base = s.split(':').next().unwrap_or(s);
                            if is_ident_str(base) {
                                self.script.string_symbol_refs.insert(base.to_string());
                                self.script.call_refs.insert(base.to_string());
                                self.script.self_refs.insert(base.to_string());
                                self.script.ref_hits.push(RefHit {
                                    name: base.to_string(),
                                    line: call_line,
                                });
                            }
                        }
                        StringArgMode::None => {}
                    }
                }
                _ => {}
            }
            scan_pos += 1;
        }
    }

    fn record_res_or_dynamic(
        &mut self,
        s: &str,
        kind: ResRefKind,
        line: usize,
        is_concat_or_fmt: bool,
    ) {
        if s.starts_with("uid://") {
            self.script.res_refs.push(ResRef {
                raw: s.to_string(),
                rel_path: None,
                is_uid: true,
                kind,
                line,
            });
            return;
        }

        if let Some(rel) = res_to_rel(s) {
            if let Some(dyn_pat) = extract_dynamic_pattern(&rel, is_concat_or_fmt, line) {
                self.script.dynamic_patterns.push(dyn_pat);
            } else {
                self.script.res_refs.push(ResRef {
                    raw: s.to_string(),
                    rel_path: Some(rel),
                    is_uid: false,
                    kind,
                    line,
                });
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StringArgMode {
    None,
    Resource,
    DirAccess,
    SymbolName,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlockKind {
    Control,
    Match,
    MatchArm,
    Lambda,
    Other,
}

fn count_nesting(stack: &[BlockKind]) -> usize {
    stack
        .iter()
        .filter(|b| matches!(b, BlockKind::Control | BlockKind::Match | BlockKind::Lambda))
        .count()
}

struct ComplexityState<'a> {
    func_name: &'a str,
    cyclomatic_delta: usize,
    cognitive: usize,
    max_nesting: usize,
    last_bool_op: Option<Keyword>,
    calls_super: bool,
}

impl<'a> ComplexityState<'a> {
    fn new(func_name: &'a str) -> Self {
        Self {
            func_name,
            cyclomatic_delta: 0,
            cognitive: 0,
            max_nesting: 0,
            last_bool_op: None,
            calls_super: false,
        }
    }
}

fn extract_dynamic_pattern(
    rel: &str,
    is_concat_or_fmt: bool,
    line: usize,
) -> Option<DynamicPathPattern> {
    if let Some(idx) = rel.find('%') {
        let prefix = rel[..idx].to_string();
        let after = &rel[idx + 1..];
        let suffix = after
            .find(|c: char| c.is_ascii_alphabetic())
            .map(|k| after[k + 1..].to_string())
            .filter(|s| !s.is_empty());
        return Some(DynamicPathPattern {
            prefix,
            suffix,
            line,
        });
    }
    if let Some(idx) = rel.find('{') {
        let prefix = rel[..idx].to_string();
        let suffix = rel[idx..]
            .find('}')
            .map(|k| rel[idx + k + 1..].to_string())
            .filter(|s| !s.is_empty());
        return Some(DynamicPathPattern {
            prefix,
            suffix,
            line,
        });
    }
    if rel.ends_with('/') || is_concat_or_fmt {
        return Some(DynamicPathPattern {
            prefix: rel.to_string(),
            suffix: None,
            line,
        });
    }
    None
}

fn is_ident_str(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}
