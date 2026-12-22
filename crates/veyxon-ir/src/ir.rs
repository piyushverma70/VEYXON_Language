use std::collections::HashMap;
use std::fmt;

use veyxon_diag::Span;
pub use veyxon_tensor::Dtype as TensorDtype;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ValueId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FuncId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct VarId(pub u32);

impl fmt::Display for ValueId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "%{}", self.0)
    }
}

impl fmt::Display for BlockId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bb{}", self.0)
    }
}

impl fmt::Display for FuncId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "fn{}", self.0)
    }
}

impl fmt::Display for VarId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "${}", self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrElemType {
    I32,
    F64,
    String,
    Bool,
}

impl IrElemType {
    pub fn to_ir_type(self) -> IrType {
        match self {
            IrElemType::I32 => IrType::I32,
            IrElemType::F64 => IrType::F64,
            IrElemType::String => IrType::String,
            IrElemType::Bool => IrType::Bool,
        }
    }

    pub fn from_ir_type(ty: IrType) -> Option<Self> {
        match ty {
            IrType::I32 => Some(IrElemType::I32),
            IrType::F64 => Some(IrElemType::F64),
            IrType::String => Some(IrElemType::String),
            IrType::Bool => Some(IrElemType::Bool),
            _ => None,
        }
    }
}

impl fmt::Display for IrElemType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_ir_type())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrMapKeyType {
    I32,
    String,
    Bool,
}

impl IrMapKeyType {
    pub fn to_ir_type(self) -> IrType {
        match self {
            IrMapKeyType::I32 => IrType::I32,
            IrMapKeyType::String => IrType::String,
            IrMapKeyType::Bool => IrType::Bool,
        }
    }

    pub fn to_elem_type(self) -> IrElemType {
        match self {
            IrMapKeyType::I32 => IrElemType::I32,
            IrMapKeyType::String => IrElemType::String,
            IrMapKeyType::Bool => IrElemType::Bool,
        }
    }

    pub fn from_ir_type(ty: IrType) -> Option<Self> {
        match ty {
            IrType::I32 => Some(IrMapKeyType::I32),
            IrType::String => Some(IrMapKeyType::String),
            IrType::Bool => Some(IrMapKeyType::Bool),
            _ => None,
        }
    }
}

impl fmt::Display for IrMapKeyType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_ir_type())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrType {
    I32,
    F64,
    String,
    Bool,
    List(IrElemType),
    Map(IrMapKeyType, IrElemType),
    Tensor(TensorDtype),
    Unit,
}

impl IrType {
    pub fn is_heap_ref(self) -> bool {
        matches!(
            self,
            IrType::String | IrType::List(_) | IrType::Map(_, _) | IrType::Tensor(_)
        )
    }
}

impl fmt::Display for IrType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrType::I32 => write!(f, "i32"),
            IrType::F64 => write!(f, "f64"),
            IrType::String => write!(f, "String"),
            IrType::Bool => write!(f, "Bool"),
            IrType::List(inner) => write!(f, "List<{}>", inner),
            IrType::Map(k, v) => write!(f, "Map<{}, {}>", k, v),
            IrType::Tensor(dt) => write!(f, "Tensor<{}>", dt.name()),
            IrType::Unit => write!(f, "Unit"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrConst {
    I32(i32),
    F64(f64),
    String(String),
    Bool(bool),
    Unit,
}

impl IrConst {
    pub fn ty(&self) -> IrType {
        match self {
            IrConst::I32(_) => IrType::I32,
            IrConst::F64(_) => IrType::F64,
            IrConst::String(_) => IrType::String,
            IrConst::Bool(_) => IrType::Bool,
            IrConst::Unit => IrType::Unit,
        }
    }
}

impl fmt::Display for IrConst {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrConst::I32(n) => write!(f, "{}", n),
            IrConst::F64(n) => {
                if n.fract() == 0.0 {
                    write!(f, "{:.1}", n)
                } else {
                    write!(f, "{}", n)
                }
            }
            IrConst::String(s) => write!(f, "{:?}", s),
            IrConst::Bool(b) => write!(f, "{}", b),
            IrConst::Unit => write!(f, "()"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrUnaryOp {
    Neg,
    Not,
}

impl fmt::Display for IrUnaryOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrUnaryOp::Neg => write!(f, "neg"),
            IrUnaryOp::Not => write!(f, "not"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IrBinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
}

impl fmt::Display for IrBinOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IrBinOp::Add => write!(f, "add"),
            IrBinOp::Sub => write!(f, "sub"),
            IrBinOp::Mul => write!(f, "mul"),
            IrBinOp::Div => write!(f, "div"),
            IrBinOp::Mod => write!(f, "mod"),
            IrBinOp::Eq => write!(f, "eq"),
            IrBinOp::NotEq => write!(f, "ne"),
            IrBinOp::Lt => write!(f, "lt"),
            IrBinOp::LtEq => write!(f, "le"),
            IrBinOp::Gt => write!(f, "gt"),
            IrBinOp::GtEq => write!(f, "ge"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrInterpPart {
    Text(String),
    Value(ValueId),
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrInst {
    pub kind: IrInstKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrInstKind {
    Const {
        dest: ValueId,
        ty: IrType,
        value: IrConst,
    },
    DeclVar {
        var: VarId,
        name: String,
        mutable: bool,
        ty: IrType,
        init: ValueId,
    },
    LoadVar {
        dest: ValueId,
        var: VarId,
        ty: IrType,
    },
    StoreVar {
        var: VarId,
        value: ValueId,
    },
    Unary {
        dest: ValueId,
        op: IrUnaryOp,
        operand: ValueId,
        ty: IrType,
    },
    Binary {
        dest: ValueId,
        op: IrBinOp,
        left: ValueId,
        right: ValueId,
        ty: IrType,
    },
    Interpolate {
        dest: ValueId,
        parts: Vec<IrInterpPart>,
    },
    Call {
        dest: ValueId,
        func: FuncId,
        callee: String,
        args: Vec<ValueId>,
        ty: IrType,
    },
    StdCall {
        dest: ValueId,
        module: String,
        func: String,
        args: Vec<ValueId>,
        arg_types: Vec<IrType>,
        mut_var: Option<VarId>,
        ty: IrType,
    },
    MakeList {
        dest: ValueId,
        elem_ty: IrElemType,
        elements: Vec<ValueId>,
    },
    MakeMap {
        dest: ValueId,
        key_ty: IrMapKeyType,
        val_ty: IrElemType,
    },
    IndexGet {
        dest: ValueId,
        list: ValueId,
        index: ValueId,
        elem_ty: IrElemType,
    },
    IndexSet {
        var: VarId,
        index: ValueId,
        value: ValueId,
        elem_ty: IrElemType,
    },
    ListLen {
        dest: ValueId,
        list: ValueId,
    },
    Show {
        value: ValueId,
    },
}

impl IrInstKind {
    /// Return the produced `(ValueId, IrType)` for value-producing instructions.
    pub fn dest_and_type(&self) -> Option<(ValueId, IrType)> {
        match self {
            IrInstKind::Const { dest, ty, .. }
            | IrInstKind::LoadVar { dest, ty, .. }
            | IrInstKind::Unary { dest, ty, .. }
            | IrInstKind::Binary { dest, ty, .. }
            | IrInstKind::Call { dest, ty, .. }
            | IrInstKind::StdCall { dest, ty, .. } => Some((*dest, *ty)),
            IrInstKind::MakeList { dest, elem_ty, .. } => Some((*dest, IrType::List(*elem_ty))),
            IrInstKind::MakeMap {
                dest,
                key_ty,
                val_ty,
            } => Some((*dest, IrType::Map(*key_ty, *val_ty))),
            IrInstKind::IndexGet { dest, elem_ty, .. } => Some((*dest, elem_ty.to_ir_type())),
            IrInstKind::ListLen { dest, .. } => Some((*dest, IrType::I32)),
            IrInstKind::Interpolate { dest, .. } => Some((*dest, IrType::String)),
            IrInstKind::DeclVar { .. }
            | IrInstKind::StoreVar { .. }
            | IrInstKind::IndexSet { .. }
            | IrInstKind::Show { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum IrTerminator {
    Jump {
        target: BlockId,
        span: Span,
    },
    Branch {
        cond: ValueId,
        then_bb: BlockId,
        else_bb: BlockId,
        span: Span,
    },
    Return {
        value: Option<ValueId>,
        span: Span,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrBasicBlock {
    pub id: BlockId,
    pub label: String,
    pub insts: Vec<IrInst>,
    pub terminator: Option<IrTerminator>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrParam {
    pub name: String,
    pub var: VarId,
    pub ty: IrType,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrVarInfo {
    pub id: VarId,
    pub name: String,
    pub mutable: bool,
    pub ty: IrType,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrFunction {
    pub id: FuncId,
    pub name: String,
    pub params: Vec<IrParam>,
    pub return_type: IrType,
    pub vars: Vec<IrVarInfo>,
    pub blocks: Vec<IrBasicBlock>,
    pub entry: BlockId,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IrProgram {
    pub entry_file: String,
    pub std_modules: Vec<String>,
    pub functions: Vec<IrFunction>,
    pub entry_func: FuncId,
    /// Optional mapping from VEYXON function name -> source file label for multi-file provenance.
    pub func_files: HashMap<String, String>,
}
