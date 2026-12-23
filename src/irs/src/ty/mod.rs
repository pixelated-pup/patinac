//! Types and type-related items.
//!
//! This is a semantic representation of a type used by the HIR and MIR,
//! as opposed to the syntactic types used by the AST.

/// Type layout information.
pub mod layout;

use std::{
    assert_matches,
    cell::RefCell,
    fmt::{self, Display, Formatter},
};

use foldhash::fast::RandomState as FoldRandomState;
use itertools::Itertools as _;
use ordermap::OrderMap;

use ds::{
    arena::{Arena, SideArena},
    new_id_type,
    unif_table::UnifTable,
};
use ident::Ident;

use crate::ModuleId;
use layout::Layout;

/// Interns and unifies types.
pub struct TyContext {
    store: OrderMap<Ty, TyId, FoldRandomState>,
    unif_table: RefCell<UnifTable<TyId>>,
    layouts: RefCell<SideArena<TyId, Layout>>,
    /// The variants of each [ADT][Ty::Adt].
    /// TODO: Support multiple variants.
    variants: SideArena<TyId, Variant>,
    defs: Arena<DefId, DefInfo>,
    main: Option<DefId>,
    int: TyId,
    uint: TyId,
    byte: TyId,
    float: TyId,
    bool: TyId,
    ptr: TyId,
    unit: TyId,
}

#[expect(
    clippy::as_conversions,
    reason = "All casts are u32 -> usize, and 16-bit platforms are nostd"
)]
impl TyContext {
    /// Constructs a new [`TyContext`].
    pub fn new() -> Self {
        let mut store = OrderMap::default();
        let mut unif_table = UnifTable::default();

        let mut init = |ty| {
            let id: TyId = unif_table.new_id();
            store.insert(ty, id);
            id
        };

        let int = init(Ty::Int);
        let uint = init(Ty::UInt);
        let byte = init(Ty::Byte);
        let float = init(Ty::Float);
        let bool = init(Ty::Bool);
        let ptr = init(Ty::Ptr);
        let unit = init(Ty::Tuple(Arena::new()));

        Self {
            store,
            unif_table: RefCell::new(unif_table),
            layouts: RefCell::default(),
            variants: SideArena::new(),
            defs: Arena::new(),
            main: None,
            int,
            uint,
            byte,
            float,
            bool,
            ptr,
            unit,
        }
    }

    /// Either interns the given type and returns a new ID for it,
    /// or returns it's existing ID if it's already been interned.
    pub fn intern_ty(&mut self, ty: Ty) -> TyId {
        let entry = self.store.entry(ty);
        let id = entry.or_insert_with(|| self.unif_table.get_mut().new_id());
        *id
    }

    /// Faster than `self.intern_ty(TyKind::Int)`.
    pub fn int(&self) -> TyId {
        self.int
    }

    /// Faster than `self.intern_ty(TyKind::UInt)`.
    pub fn uint(&self) -> TyId {
        self.uint
    }

    /// Faster than `self.intern_ty(TyKind::Byte)`.
    pub fn byte(&self) -> TyId {
        self.byte
    }

    /// Faster than `self.intern_ty(TyKind::Float)`.
    pub fn float(&self) -> TyId {
        self.float
    }

    /// Faster than `self.intern_ty(TyKind::Bool)`.
    pub fn bool(&self) -> TyId {
        self.bool
    }

    /// Faster than `self.intern_ty(TyKind::Ptr)`.
    pub fn ptr(&self) -> TyId {
        self.ptr
    }

    /// Faster than `self.intern_ty(TyKind::unit())`.
    pub fn unit(&self) -> TyId {
        self.unit
    }

    /// Creates a new, distinct type variable and returns it's ID.
    pub fn fresh_var(&mut self) -> TyId {
        let id = self.unif_table.get_mut().new_id();
        let (idx, value) = self.store.insert_full(Ty::Var(id), id);
        assert_matches!(value, None);
        assert_eq!(id.0.index(), idx);
        id
    }

    /// Creates a new, distinct int type variable and returns it's ID.
    pub fn fresh_int_var(&mut self) -> TyId {
        let id = self.unif_table.get_mut().new_id();
        let (idx, value) = self.store.insert_full(Ty::IntVar(id), id);
        assert_matches!(value, None);
        assert_eq!(id.0.index(), idx);
        id
    }

    /// Returns the type corresponding to the given ID.
    pub fn ty(&self, id: TyId) -> &Ty {
        let id = self.unif_table.borrow_mut().find(id);
        self.store
            .get_index(id.0.index())
            .expect("TyId without corresponding Ty!")
            .0
    }

    /// Unifies the types represented by the provided ids.
    /// Does not perform any validation, ensure the types are semantically equivalent before calling this method.
    ///
    /// Should not be called after typechecking.
    pub fn unify(&self, a: TyId, b: TyId) {
        self.unif_table.borrow_mut().unify(a, b);
    }

    /// Returns the variant of an ADT.
    ///
    /// # Panics
    /// Panics if the type is not an ADT.
    pub fn variant(&self, ty: TyId) -> &Variant {
        &self.variants[ty]
    }

    pub fn field_tys(&self, ty: TyId) -> impl Iterator<Item = (FieldId, TyId)> {
        self.variant(ty).fields.iter().map(|(f, i)| (f, i.ty))
    }
}

impl TyContext {
    /// Adds a definition and returns a new id for it.
    pub fn add_def(&mut self, def: DefInfo) -> DefId {
        self.defs.insert(def)
    }

    /// Returns the information for the given definition.
    pub fn def(&self, def: DefId) -> &DefInfo {
        &self.defs[def]
    }

    /// Returns an iterator over all of the definitions.
    pub fn defs(&self) -> impl Iterator<Item = DefId> {
        self.defs.keys()
    }

    /// Returns the main function, if it exists.
    pub const fn main(&self) -> Option<DefId> {
        self.main
    }

    /// Sets the main function.
    pub fn set_main(&mut self, main: DefId) {
        self.main = Some(main);
    }
}

impl Default for TyContext {
    fn default() -> Self {
        Self::new()
    }
}

new_id_type! {
    /// An ID representing an interned type. Information about the type can be acquired through [`TyContext::ty`].
    pub struct TyId;
}

impl TyId {
    /// Wraps this [`TyId`] alongside a [`TyContext`] so that it can be displayed.
    pub const fn display(self, ctx: &TyContext) -> TyDisplay<'_> {
        TyDisplay(self, ctx)
    }
}

/// The kinds of types.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ty {
    /// 64-bit signed integer.
    Int,
    /// 64-bit unsigned integer.
    UInt,
    /// 8-bit unsigned integer.
    Byte,
    /// Double-precision floating point number (binary64).
    Float,
    /// Truth value (`true`/`false`).
    Bool,
    /// A raw pointer.
    Ptr,
    /// A heterogenous tuple (compile-time length).
    Tuple(Arena<FieldId, TyId>),
    /// A first-class function value, implemented as a closure.
    Func(Vec<Param>, TyId),
    /// A user-defined type.
    Adt {
        /// The name of the type.
        ident: Ident,
        /// Whether the type is opaque (meaning it's fields/variants are private).
        opaque: bool,
        /// The module containing the type's definition.
        module: ModuleId,
    },
    /// A type variable, used during type inference.
    /// Stores it's own ID, so that it's distinct from every other `Var`.
    Var(TyId),
    /// A type variable, standing in for an integer. Used during type inference.
    /// Stores it's own ID, so that it's distinct from every other `IntVar`.
    IntVar(TyId),
}

/// A variant of an [ADT][Ty::Adt].
pub struct Variant {
    /// The fields of this variant.
    pub fields: Arena<FieldId, Field>,
    /// The constructor function for this variant.
    pub ctor: DefId,
}

new_id_type! {
    /// The ID of a record or tuple field, corresponding to it's source-order index.
    pub struct FieldId;
}

/// A named record field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Field {
    /// The type of the field.
    pub ty: TyId,
    /// The name of the field.
    pub ident: Ident,
}

/// A parameter of a function type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Param {
    /// The type of the paremeter.
    pub ty: TyId,
    /// Whether the parameter is mutable.
    pub mutable: bool,
}

impl Param {
    /// Wraps this `Param` alongside a `TyContext` so that it can be displayed.
    pub const fn display(self, ctx: &TyContext) -> ParamDisplay<'_> {
        ParamDisplay(self, ctx)
    }
}

/// A helper to display a `TyId` using information from the `TyContext`.
#[derive(Clone, Copy)]
pub struct TyDisplay<'ctx>(TyId, &'ctx TyContext);

impl Display for TyDisplay<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let &TyDisplay(id, ctx) = self;
        match ctx.ty(id) {
            Ty::Int => "Int".fmt(f),
            Ty::UInt => "UInt".fmt(f),
            Ty::Byte => "Byte".fmt(f),
            Ty::Float => "Float".fmt(f),
            Ty::Bool => "Bool".fmt(f),
            Ty::Ptr => todo!(),
            Ty::Tuple(elem_tys) => {
                let tys = elem_tys.iter().map(|(_, id)| id.display(ctx)).join(", ");
                write!(f, "({tys})")
            }
            Ty::Func(params, ret_ty) => {
                let params = params.iter().map(|param| param.display(ctx)).join(", ");
                write!(f, "Fn({params}) -> {}", ret_ty.display(ctx))
            }
            Ty::Adt { ident, .. } => ident.fmt(f),
            Ty::Var(id) => write!(f, "?{}", id.0),
            Ty::IntVar(_) => write!(f, "{{int}}"),
        }
    }
}

/// A helper to display a `Param` using information from the `Hir`.
#[derive(Clone, Copy)]
pub struct ParamDisplay<'ctx>(Param, &'ctx TyContext);

impl Display for ParamDisplay<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let &ParamDisplay(param, ctx) = self;
        if param.mutable {
            "mut ".fmt(f)?;
        }
        param.ty.display(ctx).fmt(f)
    }
}

new_id_type! {
    /// An ID representing a top-level definition. Information about the definition can be acquired through [`TyContext::def`].
    pub struct DefId;
}

/// Information about a top-level definition.
#[derive(Debug)]
pub struct DefInfo {
    /// The name of the definition.
    pub ident: Ident,
    /// The module containing the definition.
    pub module: ModuleId,
    /// The parent that contains this definition, used for name mangling.
    /// If this is `None`, the `module` is used in the mangled name instead.
    pub parent: Option<Parent>,
    /// The type information for the definition's parameters.
    /// Empty if it's a constant.
    pub params: Vec<Param>,
    /// The return type of the definiton if it's a function,
    /// or the type of the definition if it's a constant.
    pub ret_ty: TyId,
    /// Whether this function should use the C ABI.
    pub is_c_abi: bool,
}

#[derive(Clone, Copy, Debug)]
/// The parent of a definition.
pub enum Parent {
    /// An impl block for the given type.
    Impl(TyId),
    /// Another definition. Used for closures.
    Def(DefId),
}
