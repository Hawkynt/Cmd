//! Phase 3: how ECHO ON shows a command. cmd.exe does not print the line as read but re-renders
//! the tree phase 2 built: every command followed by a blank, redirections as ` 1>file`, IF
//! comparisons with blanks around the operator, blocks as `(… ) `, FOR variables with one `%`
//! (recorded from cmd.exe, spec §3 "Phase 3").

use crate::ast::{CmpOp, Cond, ForKind, ForNode, IfNode, Node, Redir, RedirKind};

/// The text ECHO ON prints for `node`.
pub fn render(node: &Node) -> String {
    match node {
        Node::Empty => String::new(),
        Node::Rem(text) => with_blank(text, ""),
        Node::Simple(s) => with_blank(&s.text, &redirs(&s.redirs)),
        Node::Block { body, redirs: r } => {
            let inner: Vec<String> = body.iter().map(render).collect();
            format!("({}){} ", inner.join(""), redirs(r))
        }
        Node::If(i) => {
            let mut out = if_head(i);
            out.push_str(&render(&i.then));
            if let Some(other) = &i.otherwise {
                out.push_str("else ");
                out.push_str(&render(other));
            }
            out
        }
        Node::For(f) => format!("{}{}", for_head(f), render(&f.body)),
        Node::Pipe(a, b) => format!("{} | {}", render(a), render(b)),
        Node::And(a, b) => format!("{} && {}", render(a), render(b)),
        Node::Or(a, b) => format!("{} || {}", render(a), render(b)),
        Node::Seq(a, b) => format!("{} & {}", render(a), render(b)),
    }
}

/// The text a pipe hands to the child interpreter that runs one internal side (spec §5.2). A
/// simple command keeps its text as written (`echo x| more` prints `x`, `echo x | more` prints
/// `x `); inside a compound command every command is trimmed, the lines of a block are joined by
/// ` & ` and the block is framed as `( … )`, so `(echo a& echo b) | more` prints `a ` and `b `
/// (recorded from cmd.exe).
pub fn render_pipe_side(node: &Node) -> String {
    match node {
        Node::Simple(s) => format!("{}{}", s.text.trim_start(), redirs(&s.redirs)),
        _ => render_child(node),
    }
}

/// [`render_pipe_side`] for a command inside a compound one.
fn render_child(node: &Node) -> String {
    match node {
        Node::Empty => String::new(),
        Node::Rem(text) => text.trim().to_string(),
        Node::Simple(s) => format!("{}{}", s.text.trim(), redirs(&s.redirs)),
        Node::Block { body, redirs: r } => {
            let inner: Vec<String> = body.iter().filter(|n| !matches!(n, Node::Empty)).map(render_child).collect();
            format!("( {} ){}", inner.join(" & "), redirs(r))
        }
        // The head of an IF or FOR reads as ECHO ON shows it; only the commands take the child's form.
        Node::If(i) => match &i.otherwise {
            Some(other) => format!("{}{} else {}", if_head(i), render_child(&i.then), render_child(other)),
            None => format!("{}{}", if_head(i), render_child(&i.then)),
        },
        Node::For(f) => format!("{}{}", for_head(f), render_child(&f.body)),
        Node::Pipe(a, b) => format!("{} | {}", render_child(a), render_child(b)),
        Node::And(a, b) => format!("{} && {}", render_child(a), render_child(b)),
        Node::Or(a, b) => format!("{} || {}", render_child(a), render_child(b)),
        Node::Seq(a, b) => format!("{} & {}", render_child(a), render_child(b)),
    }
}

/// A command with arguments or redirections gets a trailing blank; a bare one (`echo`) does not.
fn with_blank(text: &str, redirs: &str) -> String {
    let bare = !text.trim().contains(|c: char| c.is_whitespace() || ",;=".contains(c));
    if bare && redirs.is_empty() { text.trim_end().to_string() } else { format!("{text}{redirs} ") }
}

/// `if [/I] [not] <condition> `, the part of an IF before its command.
fn if_head(i: &IfNode) -> String {
    let mut out = String::from("if ");
    if i.ignore_case {
        out.push_str("/I ");
    }
    if i.negate {
        out.push_str("not ");
    }
    out.push_str(&match &i.cond {
        Cond::Exist(p) => format!("exist {p}"),
        Cond::Defined(v) => format!("defined {v}"),
        Cond::ErrorLevel(n) => format!("errorlevel {n}"),
        Cond::CmdExtVersion(n) => format!("cmdextversion {n}"),
        Cond::Compare { lhs, op, rhs } => format!("{lhs} {} {rhs}", operator(*op)),
    });
    out.push(' ');
    out
}

/// `for [switch] %v in (set) do `, the part of a FOR before its body.
fn for_head(f: &ForNode) -> String {
    let switch = match f.kind {
        ForKind::Files => String::new(),
        ForKind::Dirs => "/D ".into(),
        ForKind::Recursive if f.options.is_empty() => "/R ".into(),
        ForKind::Recursive => format!("/R {} ", f.options),
        ForKind::Numeric => "/L ".into(),
        ForKind::Lines if f.options.is_empty() => "/F ".into(),
        ForKind::Lines => format!("/F {} ", f.options),
    };
    format!("for {switch}%{} in ({}) do ", f.var, f.set)
}

fn operator(op: CmpOp) -> &'static str {
    match op {
        CmpOp::Eq => "==",
        CmpOp::Equ => "EQU",
        CmpOp::Neq => "NEQ",
        CmpOp::Lss => "LSS",
        CmpOp::Leq => "LEQ",
        CmpOp::Gtr => "GTR",
        CmpOp::Geq => "GEQ",
    }
}

fn redirs(list: &[Redir]) -> String {
    list.iter()
        .map(|r| match &r.kind {
            RedirKind::Out { target, append: false } => format!(" {}>{target}", r.fd),
            RedirKind::Out { target, append: true } => format!(" {}>>{target}", r.fd),
            RedirKind::In(source) => format!(" {}<{source}", r.fd),
            RedirKind::Dup(to) => format!(" {}>&{to}", r.fd),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse_line;

    fn shown(line: &str) -> String {
        render(&parse_line(line).unwrap().node)
    }

    #[test]
    fn commands_are_rendered_the_way_cmd_exe_echoes_them() {
        assert_eq!(shown("echo hello"), "echo hello ");
        assert_eq!(shown("echo"), "echo");
        assert_eq!(shown("rem a remark"), "rem a remark ");
        assert_eq!(shown("echo  two  spaces"), "echo  two  spaces ");
        assert_eq!(shown("if 1==1 echo yes"), "if 1 == 1 echo yes ");
        assert_eq!(shown("(echo block)"), "(echo block ) ");
        assert_eq!(shown("echo a & echo b"), "echo a   & echo b ");
        assert_eq!(shown("echo redirect>nul"), "echo redirect 1>nul ");
        assert_eq!(shown("for %a in (1 2) do echo %a"), "for %a in (1 2) do echo %a ");
    }

    #[test]
    fn a_pipe_side_is_rendered_the_way_cmd_exe_hands_it_to_the_child() {
        let side = |line: &str| render_pipe_side(&parse_line(line).unwrap().node);
        assert_eq!(side("echo x"), "echo x");
        assert_eq!(side("echo x "), "echo x ");
        assert_eq!(side("(echo a& echo b)"), "( echo a & echo b )");
        assert_eq!(side("(echo a & echo b)"), "( echo a & echo b )");
        assert_eq!(side("if 1==1 (echo yes) else echo no"), "if 1 == 1 ( echo yes ) else echo no");
        assert_eq!(side("for %a in (1) do (echo %a)"), "for %a in (1) do ( echo %a )");
    }
}
