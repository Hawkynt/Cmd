//! The tree phase 2 builds from one logical line. Command text is kept as written (carets removed,
//! quotes kept) because phases 4 and 5 still run on it, once per execution.

/// A redirection of one handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redir {
    /// 0 = stdin, 1 = stdout, 2 = stderr.
    pub fd: u8,
    pub kind: RedirKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RedirKind {
    /// `>` / `>>` to a file.
    Out { target: String, append: bool },
    /// `<` from a file.
    In(String),
    /// `n>&m`: handle `fd` becomes a copy of handle `m`.
    Dup(u8),
}

/// One command, the text after the command name included.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Simple {
    pub text: String,
    pub redirs: Vec<Redir>,
    /// A leading `@` hides the command from ECHO ON.
    pub quiet: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    /// `==`: always a string comparison.
    Eq,
    Equ,
    Neq,
    Lss,
    Leq,
    Gtr,
    Geq,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cond {
    Exist(String),
    Defined(String),
    ErrorLevel(String),
    CmdExtVersion(String),
    Compare { lhs: String, op: CmpOp, rhs: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IfNode {
    pub negate: bool,
    pub ignore_case: bool,
    pub cond: Cond,
    pub then: Node,
    pub otherwise: Option<Node>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ForKind {
    /// Plain FOR: words and file wildcards.
    Files,
    /// `/D`: directory wildcards.
    Dirs,
    /// `/R [root]`: the set in every directory below the root.
    Recursive,
    /// `/L (start,step,end)`.
    Numeric,
    /// `/F ["options"]`: lines of files, strings or command output.
    Lines,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForNode {
    pub kind: ForKind,
    pub var: char,
    /// The text between the parentheses after IN.
    pub set: String,
    /// `/F` options, or the `/R` root, as written.
    pub options: String,
    pub body: Node,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Empty,
    /// `REM text`: does nothing, but ECHO ON shows it.
    Rem(String),
    Simple(Simple),
    Block {
        body: Vec<Node>,
        redirs: Vec<Redir>,
    },
    If(Box<IfNode>),
    For(Box<ForNode>),
    /// `a | b`
    Pipe(Box<Node>, Box<Node>),
    /// `a && b`
    And(Box<Node>, Box<Node>),
    /// `a || b`
    Or(Box<Node>, Box<Node>),
    /// `a & b`
    Seq(Box<Node>, Box<Node>),
}
