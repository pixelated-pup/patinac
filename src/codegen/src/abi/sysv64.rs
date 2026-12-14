use irs::ty::{FieldId, Param, Ty, TyContext, TyId};

use crate::{
    CodegenState,
    abi::{FuncSig, ParamAbi, ParamAttrs, PassMode},
};

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    pub fn func_sig_sysv64(&self, params: &[Param], ret_ty: TyId) -> FuncSig {
        let params = params
            .iter()
            .map(|p| {
                if p.mutable {
                    let mode = PassMode::Pointer(ParamAttrs::DEFAULT_PTR_ATTRS);
                    ParamAbi { ty: p.ty, mode }
                } else {
                    self.param_abi_sysv64(p.ty, false)
                }
            })
            .collect();

        let ret = self.param_abi_sysv64(ret_ty, true);

        FuncSig { params, ret }
    }

    fn param_abi_sysv64(&self, ty: TyId, ret: bool) -> ParamAbi {
        let mode = match classify(self.ty_ctx, ty) {
            Class::Single(CoreClass::None) => PassMode::Ignore,
            Class::Single(_) | Class::Pair(_) => {
                let mut attrs = ParamAttrs::NoUndef;
                if let Ty::Bool = self.ty_ctx.get_ty(ty) {
                    attrs.insert(ParamAttrs::ZeroExt);
                }
                PassMode::Direct(attrs)
            }
            Class::Memory => {
                if ret {
                    PassMode::Pointer(ParamAttrs::DEFAULT_PTR_ATTRS)
                } else {
                    PassMode::Stack(ParamAttrs::DEFAULT_PTR_ATTRS)
                }
            }
        };

        ParamAbi { ty, mode }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    Single(CoreClass),
    Pair([CoreClass; 2]),
    Memory,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoreClass {
    Int,
    Sse,
    None,
}

fn classify(ty_ctx: &TyContext, ty: TyId) -> Class {
    match ty_ctx.get_ty(ty) {
        Ty::Int | Ty::UInt | Ty::Byte | Ty::Bool => Class::Single(CoreClass::Int),
        Ty::Float => Class::Single(CoreClass::Sse),
        Ty::Tuple(field_tys) => {
            classify_aggregate(ty_ctx, ty, field_tys.iter().map(|(id, ty)| (id, *ty)))
        }
        Ty::Func(_, _) => todo!(),
        Ty::Named { fields, .. } => {
            classify_aggregate(ty_ctx, ty, fields.iter().map(|(id, field)| (id, field.ty)))
        }
        Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
    }
}

fn classify_aggregate(
    ty_ctx: &TyContext,
    ty: TyId,
    field_tys: impl IntoIterator<Item = (FieldId, TyId)>,
) -> Class {
    let layout = ty_ctx.layout_of(ty);
    let num_eightbytes = layout.size.div_ceil(8);
    match num_eightbytes {
        0 => Class::Single(CoreClass::None),
        1 => {
            let mut class = Class::Single(CoreClass::None);

            for (_, field_ty) in field_tys {
                let field_class = classify(ty_ctx, field_ty);
                class = merge_classes(class, field_class);
            }

            class
        }
        2 => {
            let layout_fields = layout.fields.as_ref().expect("type has fields");

            let mut classes = [CoreClass::None; 2];

            for (field, field_ty) in field_tys {
                let eightbyte = (layout_fields.offsets[field] > 8) as usize;
                let field_class = classify(ty_ctx, field_ty);
                match merge_classes(Class::Single(classes[eightbyte]), field_class) {
                    Class::Single(new_class) => classes[eightbyte] = new_class,
                    Class::Pair(_) => {
                        // A field within a single eightbyte should never be a pair.
                        panic!()
                    }
                    Class::Memory => return Class::Memory,
                }
            }

            // match &layout.variants {
            //     Variants::Single { .. } | Variants::Empty => {}
            //     Variants::Multiple { variants, .. } => {
            //         // Treat enum variants like union members.
            //         for variant_idx in variants.indices() {
            //             classify(cx, layout.for_variant(cx, variant_idx), cls, off)?;
            //         }
            //     }
            // }

            Class::Pair(classes)
        }
        3.. => Class::Memory,
    }
}

fn merge_classes(class_a: Class, class_b: Class) -> Class {
    match (class_a, class_b) {
        (_, _) if class_a == class_b => class_a,
        (Class::Single(CoreClass::None), _) => class_b,
        (_, Class::Single(CoreClass::None)) => class_a,
        (Class::Memory, _) | (_, Class::Memory) => Class::Memory,
        (Class::Single(CoreClass::Int), _) | (_, Class::Single(CoreClass::Int)) => {
            Class::Single(CoreClass::Int)
        }
        _ => Class::Single(CoreClass::Sse),
    }
}
