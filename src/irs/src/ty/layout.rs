use std::sync::Arc;

use ds::arena::SideArena;

use crate::ty::{FieldId, Ty, TyContext, TyId};

/// The layout information of a type.
/// Acquired through [`TyContext::layout_of`].
#[derive(Clone, Debug)]
pub struct Layout {
    /// Inline size, in bytes.
    pub size: u32,
    /// Alignment, in bytes. Assumed to never be larger than 8.
    pub align: u32,
    /// If this type is uninhabited.
    pub uninhabited: bool,
    /// Field layout, if this is a record or tuple. Reference-counted for caching.
    pub fields: Option<Arc<FieldLayout>>,
}

impl Layout {
    /// Returns whether the type is a ZST.
    pub fn is_zst(&self) -> bool {
        self.size == 0
    }
}

/// The layout of the fields in a product type.
#[derive(Debug, Default)]
pub struct FieldLayout {
    /// Offsets for the first byte of each field.
    pub offsets: SideArena<FieldId, u32>,
    /// The in-memory order of the fields.
    pub order: Vec<FieldId>,
}

impl TyContext {
    /// Returns the [`Layout`] of a type. Performs caching.
    ///
    /// # Panics
    /// Panics if the provided type is a [`Ty::Var`] or [`Ty::IntVar`].
    pub fn layout_of(&self, ty: TyId) -> Layout {
        if let Some(ty) = self.layouts.borrow().get(ty) {
            return ty.clone();
        }

        let layout = match self.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Float | Ty::Ptr => Layout {
                size: 8,
                align: 8,
                uninhabited: false,
                fields: None,
            },
            Ty::Byte | Ty::Bool => Layout {
                size: 1,
                align: 1,
                uninhabited: false,
                fields: None,
            },
            Ty::Tuple(field_tys) => {
                self.layout_of_aggregate(field_tys.iter().map(|(field, ty)| (field, *ty)))
            }
            Ty::Func(_, _) => Layout {
                size: 16,
                align: 8,
                uninhabited: false,
                fields: None,
            },
            Ty::Adt { .. } => self.layout_of_aggregate(self.field_tys(ty)),
            Ty::Var(_) | Ty::IntVar(_) => panic!("Attempted to compute layout of type variable"),
        };
        self.layouts.borrow_mut().insert(ty, layout.clone());
        layout
    }

    fn layout_of_aggregate(&self, field_tys: impl IntoIterator<Item = (FieldId, TyId)>) -> Layout {
        let fields = {
            let mut fields: Vec<(FieldId, Layout)> = field_tys
                .into_iter()
                .map(|(field, ty)| (field, self.layout_of(ty)))
                .collect();
            fields.sort_by_key(|(_, layout)| layout.align);
            fields
        };

        let align = fields
            .iter()
            .map(|(_, layout)| layout.align)
            .max()
            .unwrap_or(1);

        let mut size = 0;
        let mut uninhabited = false;
        let mut field_layout = FieldLayout::default();

        for (id, layout) in fields {
            uninhabited |= layout.uninhabited;
            let align = layout.align;
            // Add padding after the previous field.
            let padding = (align - (size % align)) % align;
            field_layout.offsets.insert(id, size + padding);
            size += padding + layout.size
        }

        size += (align - (size % align)) % align;

        Layout {
            size,
            align,
            uninhabited,
            fields: Some(Arc::new(field_layout)),
        }
    }

    /// Returns whether the type is a ZST.
    /// Shorthand for `self.layout_of(ty).is_zst()`.
    pub fn is_zst(&self, ty: TyId) -> bool {
        self.layout_of(ty).is_zst()
    }

    /// True if the type can just be bitwise copied without any additional code.
    pub fn is_trivial(&self, ty: TyId) -> bool {
        match self.ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool | Ty::Ptr => true,
            Ty::Tuple(field_tys) => field_tys.iter().all(|(_, ty)| self.is_trivial(*ty)),
            Ty::Func(_, _) => false,
            // Ty::Adt { .. } => self.variants[ty]
            //     .iter()
            //     .flat_map(|v| v.fields.values())
            //     .all(|f| self.is_trivial(f.ty)),
            Ty::Adt { .. } => self.field_tys(ty).all(|(_, ty)| self.is_trivial(ty)),
            Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variables in codegen"),
        }
    }
}
