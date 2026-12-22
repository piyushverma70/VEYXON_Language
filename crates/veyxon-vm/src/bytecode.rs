use std::fmt;

use veyxon_diag::Span;
use veyxon_ir::{IrConst, IrElemType, IrMapKeyType, IrType};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Reg(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Slot(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConstIdx(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FnIdx(pub u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Addr(pub u32);

impl fmt::Display for Reg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "r{}", self.0)
    }
}

impl fmt::Display for Slot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "s{}", self.0)
    }
}

impl fmt::Display for ConstIdx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "k{}", self.0)
    }
}

impl fmt::Display for FnIdx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "fn{}", self.0)
    }
}

impl fmt::Display for Addr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}", self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BcInterpPart {
    Text(String),
    Reg(Reg),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    LoadConst {
        dst: Reg,
        k: ConstIdx,
    },
    Move {
        dst: Reg,
        src: Reg,
    },
    LoadSlot {
        dst: Reg,
        slot: Slot,
    },
    StoreSlot {
        slot: Slot,
        src: Reg,
        take: bool,
    },
    Neg {
        dst: Reg,
        src: Reg,
    },
    Convert {
        dst: Reg,
        src: Reg,
        to: IrType,
    },
    Not {
        dst: Reg,
        src: Reg,
    },
    Add {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Sub {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Mul {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Div {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Mod {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Eq {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    NotEq {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Lt {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    LtEq {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Gt {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    GtEq {
        dst: Reg,
        a: Reg,
        b: Reg,
    },
    Interpolate {
        dst: Reg,
        parts: Vec<BcInterpPart>,
    },
    Call {
        dst: Reg,
        func: FnIdx,
        args: Vec<Reg>,
    },
    StdCall {
        dst: Reg,
        name: String,
        args: Vec<Reg>,
        result_ty: IrType,
    },
    MakeList {
        dst: Reg,
        elem_ty: IrElemType,
        elements: Vec<Reg>,
    },
    MakeMap {
        dst: Reg,
        key_ty: IrMapKeyType,
        val_ty: IrElemType,
    },
    IndexGet {
        dst: Reg,
        list: Reg,
        index: Reg,
    },
    IndexSet {
        slot: Slot,
        index: Reg,
        value: Reg,
    },
    ListLen {
        dst: Reg,
        list: Reg,
    },
    Show {
        src: Reg,
    },
    Jump {
        target: Addr,
    },
    Branch {
        cond: Reg,
        then_addr: Addr,
        else_addr: Addr,
    },
    Ret {
        src: Option<Reg>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct BcInst {
    pub op: Op,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BcFunction {
    pub name: String,
    pub arity: u16,
    pub param_types: Vec<IrType>,
    pub param_slots: Vec<Slot>,
    pub return_type: IrType,
    pub reg_count: u16,
    pub slot_count: u16,
    pub slot_types: Vec<IrType>,
    pub code: Vec<BcInst>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BytecodeModule {
    pub entry_file: String,
    pub std_modules: Vec<String>,
    pub constants: Vec<IrConst>,
    pub functions: Vec<BcFunction>,
    pub entry_func: FnIdx,
}
