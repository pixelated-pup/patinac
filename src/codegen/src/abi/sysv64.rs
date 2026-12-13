use irs::ty::{FieldId, Param, Ty, TyContext, TyId, layout::Layout};

use crate::{
    CodegenState,
    abi::{CCallConv, FuncSig, ParamAbi, ParamAttrs, PassMode},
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

        FuncSig {
            params,
            ret: self.param_abi_sysv64(ret_ty, true),
        }
    }

    fn param_abi_sysv64(&self, ty: TyId, ret: bool) -> ParamAbi {
        let mut class = classify(self.ty_ctx, ty);

        if !ret && let Ok(cls) = class {
            let mut needed_int = 0;
            let mut needed_sse = 0;
            match cls {
                Class::Single(CoreClass::Int) => needed_int += 1,
                Class::Single(CoreClass::Sse) => needed_sse += 1,
                Class::Pair([class_a, class_b]) => todo!(),
                _ => {}
            }
            match (
                self.int_regs.checked_sub(needed_int),
                self.sse_regs.checked_sub(needed_sse),
            ) {
                (Some(left_int), Some(left_sse)) => {
                    self.int_regs = left_int;
                    self.sse_regs = left_sse;
                }
                _ => {
                    // Not enough registers for this argument, so it will be
                    // passed on the stack, but we only mark aggregates
                    // explicitly as indirect `byval` arguments, as LLVM will
                    // automatically put immediates on the stack itself.
                    if arg.layout.is_aggregate() {
                        class = Class::Memory;
                    }
                }
            }
        }

        let mode = match class {
            Class::Single(CoreClass::None) => PassMode::Ignore,
            Class::Single(_) => {
                let mut attrs = ParamAttrs::NoUndef;
                if !ret {
                    // The x86_64 psABI does not require extension of integer arguments (except
                    // for bools to 8 bits). However, Clang prior to version 24 assumes extended
                    // arguments. To be compatible with both old Clang and the psABI, extend at
                    // the call-site, without assuming extension in the callee.
                    attrs.insert(ParamAttrs::ZeroExt);
                    //arg.extend_integer_width_to_without_assuming_extension(32);
                } else if let Ty::Bool = self.ty_ctx.get_ty(ty) {
                    // The x86_64 psABI requires bools to be zero-extended to 8 bits, with high
                    // bits unspecified. zeroext i1 has this behavior in the LLVM X86 backend.
                    attrs.insert(ParamAttrs::ZeroExt);
                }
                PassMode::Direct(attrs)
            }
            Class::Pair([class_a, class_b]) => {
                // split into sized chunks passed individually
                // if arg.layout.is_aggregate()
                let size = arg.layout.size;
                arg.cast_to(cast_target(cls, size));
                todo!()
            }
            Class::Memory => {
                if ret {
                    // `sret` parameter thus one less integer register available
                    // NOTE(eddyb) return is handled first, so no registers
                    // should've been used yet.
                    assert_eq!(self.int_regs, MAX_INT_REGS);
                    self.int_regs -= 1;
                    PassMode::Pointer(ParamAttrs::DEFAULT_PTR_ATTRS)
                } else {
                    PassMode::Stack(ParamAttrs::DEFAULT_PTR_ATTRS)
                }
            }
        };

        ParamAbi { ty, mode }
    }
}

const MAX_INT_REGS: usize = 6;
const MAX_SSE_REGS: usize = 8;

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
