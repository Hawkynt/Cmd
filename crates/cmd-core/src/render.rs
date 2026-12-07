//! Phase 3: how ECHO ON shows a command. cmd.exe does not print the line as read but re-renders
//! the tree phase 2 built: every command followed by a blank, redirections as ` 1>file`, IF
//! comparisons with blanks around the operator, blocks as `(… ) `, FOR variables with one `%`
//! (recorded from cmd.exe, spec §3 "Phase 3").

use crate::ast::{CmpOp, Cond, ForKind, Node, Redir, RedirKind};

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
            out.push_str(&render(&i.then));
            if let Some(other) = &i.otherwise {
                out.push_str("else ");
                out.push_str(&render(other));
            }
            out
        }
        Node::For(f) => {
            let switch = match f.kind {
                ForKind::Files => String::new(),
                ForKind::Dirs => "/D ".into(),
                ForKind::Recursive if f.options.is_empty() => "/R ".into(),
                ForKind::Recursive => format!("/R {} ", f.options),
                ForKind::Numeric => "/L ".into(),
                ForKind::Lines if f.options.is_empty() => "/F ".into(),
                ForKind::Lines => format!("/F {} ", f.options),
            };
            format!("for {switch}%{} in ({}) do {}", f.var, f.set, render(&f.body))
        }
        Node::Pipe(a, b) => format!("{} | {}", render(a), render(b)),
        Node::And(a, b) => format!("{} && {}", render(a), render(b)),
        Node::Or(a, b) => format!("{} || {}", render(a), render(b)),
        Node::Seq(a, b) => format!("{} & {}", render(a), render(b)),
    }
}

/// A command with arguments or redirections gets a trailing blank; a bare one (`echo`) does not.
fn with_blank(text: &str, redirs: &str) -> String {
    let bare = !text.trim().contains(|c: char| c.is_whitespace() || ",;=".contains(c));
    if bare && redirs.is_empty() { text.trim_end().to_string() } else { format!("{text}{redirs} ") }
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
}
