use ds::arena::SideArena;

use crate::ty::{FieldId, Ty, TyContext, TyId};

/// Size of a pointer in bytes.
pub const PTR_SIZE: u32 = 8;

#[derive(Debug)]
pub struct Layout {
    /// Inline size, in bytes.
    pub size: u32,
    /// Alignment, in bytes.
    pub align: u32,
    pub uninhabited: bool,
    pub pass_kind: PassKind,
    pub field_offsets: Option<SideArena<FieldId, u32>>,
}

impl Layout {
    pub fn is_zst(&self) -> bool {
        self.size == 0
    }
}

#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum PassKind {
    DontPass,
    ByPointer,
    Direct,
}

impl TyContext {
    /// # Panics
    /// Panics if the provided type is a [`Ty::Var`] or [`Ty::IntVar`].
    pub fn layout_of(&self, ty: TyId) -> &Layout {
        let layout = match self.get_ty(ty) {
            Ty::Int | Ty::UInt | Ty::Float => Layout {
                size: 8,
                align: 8,
                uninhabited: false,
                pass_kind: PassKind::Direct,
                field_offsets: None,
            },
            Ty::Byte | Ty::Bool => Layout {
                size: 1,
                align: 1,
                uninhabited: false,
                pass_kind: PassKind::Direct,
                field_offsets: None,
            },
            Ty::Tuple(field_tys) => {
                let align = field_tys
                    .values()
                    .map(|&ty| self.layout_of(ty).align)
                    .max()
                    .unwrap_or(1);

                let mut sorted_field_tys: Vec<(FieldId, &TyId)> = field_tys.iter().collect();
                sorted_field_tys.sort_by_key(|&(_, &ty)| self.layout_of(ty).align);

                let mut size = 0;
                let mut uninhabited = false;
                let mut offsets = SideArena::new();

                for (id, ty) in sorted_field_tys {
                    let layout = self.layout_of(*ty);
                    uninhabited |= layout.uninhabited;
                    let align = layout.align;
                    // Add padding after the previous field.
                    let padding = (align - (size % align)) % align;
                    offsets.insert(id, size + padding);
                    size += padding + layout.size
                }

                size += (align - (size % align)) % align;

                let pass_kind = if size == 0 {
                    PassKind::DontPass
                } else if size <= 8 {
                    PassKind::Direct
                } else {
                    PassKind::ByPointer
                };

                Layout {
                    size,
                    align,
                    uninhabited,
                    pass_kind,
                    field_offsets: Some(offsets),
                }
            }
            Ty::Func(_, _) => Layout {
                size: PTR_SIZE * 4,
                align: PTR_SIZE,
                uninhabited: false,
                pass_kind: PassKind::ByPointer,
                field_offsets: None,
            },
            Ty::Named {
                ident,
                opaque,
                fields,
                ctor,
                module,
            } => todo!(),
            Ty::Var(_) | Ty::IntVar(_) => panic!("Attempted to compute layout of type variable"),
        };

        todo!()
    }

    pub fn is_indirect(&self, ty: TyId) -> bool {
        self.layout_of(ty).pass_kind == PassKind::ByPointer
    }

    pub fn should_pass(&self, ty: TyId) -> bool {
        self.layout_of(ty).pass_kind != PassKind::DontPass
    }

    pub fn is_zst(&self, ty: TyId) -> bool {
        self.layout_of(ty).size == 0
    }

    pub fn is_trivial(&self, ty: TyId) -> bool {
        match self.get_ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool => true,
            Ty::Tuple(field_tys) => field_tys.iter().all(|(_, ty)| self.is_trivial(*ty)),
            Ty::Func(_, _) => false,
            Ty::Named { fields, .. } => fields.values().all(|field| self.is_trivial(field.ty)),
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variables in codegen"),
        }
    }
}
