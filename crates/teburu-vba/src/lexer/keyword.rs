/// Case-insensitive VBA language keyword.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Keyword {
    /// `Alias`
    Alias,
    /// `And`
    And,
    /// `As`
    As,
    /// `Attribute`
    Attribute,
    /// `Base`
    Base,
    /// `Binary`
    Binary,
    /// `ByRef`
    ByRef,
    /// `ByVal`
    ByVal,
    /// `Call`
    Call,
    /// `Case`
    Case,
    /// `Class`
    Class,
    /// `Compare`
    Compare,
    /// `Const`
    Const,
    /// `Database`
    Database,
    /// `Declare`
    Declare,
    /// `Dim`
    Dim,
    /// `Do`
    Do,
    /// `Each`
    Each,
    /// `Else`
    Else,
    /// `ElseIf`
    ElseIf,
    /// `Empty`
    Empty,
    /// `End`
    End,
    /// `Enum`
    Enum,
    /// `Eqv`
    Eqv,
    /// `Erase`
    Erase,
    /// `Error`
    Error,
    /// `Event`
    Event,
    /// `Exit`
    Exit,
    /// `Explicit`
    Explicit,
    /// `False`
    False,
    /// `For`
    For,
    /// `Friend`
    Friend,
    /// `Function`
    Function,
    /// `Get`
    Get,
    /// `GoSub`
    GoSub,
    /// `GoTo`
    GoTo,
    /// `If`
    If,
    /// `Imp`
    Imp,
    /// `Implements`
    Implements,
    /// `Is`
    Is,
    /// `Let`
    Let,
    /// `Lib`
    Lib,
    /// `Like`
    Like,
    /// `Loop`
    Loop,
    /// `Me`
    Me,
    /// `Mod`
    Mod,
    /// `Module`
    Module,
    /// `New`
    New,
    /// `Next`
    Next,
    /// `Not`
    Not,
    /// `Nothing`
    Nothing,
    /// `Null`
    Null,
    /// `On`
    On,
    /// `Option`
    Option,
    /// `Optional`
    Optional,
    /// `Or`
    Or,
    /// `ParamArray`
    ParamArray,
    /// `Preserve`
    Preserve,
    /// `Private`
    Private,
    /// `Property`
    Property,
    /// `Public`
    Public,
    /// `PtrSafe`
    PtrSafe,
    /// `ReDim`
    ReDim,
    /// `Rem`
    Rem,
    /// `Resume`
    Resume,
    /// `Return`
    Return,
    /// `Select`
    Select,
    /// `Set`
    Set,
    /// `Static`
    Static,
    /// `Step`
    Step,
    /// `Stop`
    Stop,
    /// `Sub`
    Sub,
    /// `Then`
    Then,
    /// `To`
    To,
    /// `True`
    True,
    /// `Type`
    Type,
    /// `Until`
    Until,
    /// `Wend`
    Wend,
    /// `While`
    While,
    /// `With`
    With,
    /// `WithEvents`
    WithEvents,
    /// `Xor`
    Xor,
}

impl Keyword {
    /// Resolves an identifier spelling to a keyword using ASCII
    /// case-insensitive comparison.
    #[must_use]
    pub fn from_ident(ident: &str) -> Option<Self> {
        let lower = ident.to_ascii_lowercase();
        Some(match lower.as_str() {
            "alias" => Self::Alias,
            "and" => Self::And,
            "as" => Self::As,
            "attribute" => Self::Attribute,
            "base" => Self::Base,
            "binary" => Self::Binary,
            "byref" => Self::ByRef,
            "byval" => Self::ByVal,
            "call" => Self::Call,
            "case" => Self::Case,
            "class" => Self::Class,
            "compare" => Self::Compare,
            "const" => Self::Const,
            "database" => Self::Database,
            "declare" => Self::Declare,
            "dim" => Self::Dim,
            "do" => Self::Do,
            "each" => Self::Each,
            "else" => Self::Else,
            "elseif" => Self::ElseIf,
            "empty" => Self::Empty,
            "end" => Self::End,
            "enum" => Self::Enum,
            "eqv" => Self::Eqv,
            "erase" => Self::Erase,
            "error" => Self::Error,
            "event" => Self::Event,
            "exit" => Self::Exit,
            "explicit" => Self::Explicit,
            "false" => Self::False,
            "for" => Self::For,
            "friend" => Self::Friend,
            "function" => Self::Function,
            "get" => Self::Get,
            "gosub" => Self::GoSub,
            "goto" => Self::GoTo,
            "if" => Self::If,
            "imp" => Self::Imp,
            "implements" => Self::Implements,
            "is" => Self::Is,
            "let" => Self::Let,
            "lib" => Self::Lib,
            "like" => Self::Like,
            "loop" => Self::Loop,
            "me" => Self::Me,
            "mod" => Self::Mod,
            "module" => Self::Module,
            "new" => Self::New,
            "next" => Self::Next,
            "not" => Self::Not,
            "nothing" => Self::Nothing,
            "null" => Self::Null,
            "on" => Self::On,
            "option" => Self::Option,
            "optional" => Self::Optional,
            "or" => Self::Or,
            "paramarray" => Self::ParamArray,
            "preserve" => Self::Preserve,
            "private" => Self::Private,
            "property" => Self::Property,
            "public" => Self::Public,
            "ptrsafe" => Self::PtrSafe,
            "redim" => Self::ReDim,
            "rem" => Self::Rem,
            "resume" => Self::Resume,
            "return" => Self::Return,
            "select" => Self::Select,
            "set" => Self::Set,
            "static" => Self::Static,
            "step" => Self::Step,
            "stop" => Self::Stop,
            "sub" => Self::Sub,
            "then" => Self::Then,
            "to" => Self::To,
            "true" => Self::True,
            "type" => Self::Type,
            "until" => Self::Until,
            "wend" => Self::Wend,
            "while" => Self::While,
            "with" => Self::With,
            "withevents" => Self::WithEvents,
            "xor" => Self::Xor,
            _ => return None,
        })
    }
}
