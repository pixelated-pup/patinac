use irs::ty::{Param, Ty, TyContext, TyId};

use crate::abi::{FuncSig, ParamAbi, ParamAttrs, PassMode};

impl FuncSig {
    pub fn arm64(ty_ctx: &TyContext, params: &[Param], ret_ty: TyId, is_macos: bool) -> Self {
        let params = params
            .iter()
            .map(|p| {
                if p.mutable {
                    let mode = PassMode::Pointer(ParamAttrs::MUT_PTR_ATTRS);
                    ParamAbi { ty: p.ty, mode }
                } else {
                    param_abi(ty_ctx, p.ty, is_macos, false)
                }
            })
            .collect();

        FuncSig {
            params,
            ret: param_abi(ty_ctx, ret_ty, is_macos, true),
        }
    }
}

fn param_abi(ty_ctx: &TyContext, ty: TyId, is_macos: bool, is_ret: bool) -> ParamAbi {
    let mode = match ty_ctx.ty(ty) {
        // should be passed as `i64` or `double` depending on type
        Ty::Int | Ty::UInt | Ty::Float => PassMode::Direct(ParamAttrs::NoUndef),
        Ty::Byte | Ty::Bool => {
            let mut attrs = ParamAttrs::NoUndef;
            if is_macos {
                // https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms#Pass-arguments-to-functions-correctly
                attrs.insert(ParamAttrs::ZeroExt);
            }
            // should be passed as `i8`
            PassMode::Direct(attrs)
        }
        Ty::Tuple(field_tys) => {
            let layout = ty_ctx.layout_of(ty);

            if layout.is_zst() {
                // should be passed as no
                PassMode::Ignore
            } else if field_tys.len() <= 4 && field_tys.values().all(|ty| *ty == ty_ctx.float()) {
                // HFA
                // should be passed as `[N x double]` where `N` is the number of fields
                PassMode::Direct(ParamAttrs::NoUndef)
            } else if layout.size > 16 {
                // should be passed as `ptr`
                PassMode::Pointer(ParamAttrs::ptr_attrs(is_ret))
            } else {
                // should be passed as `i64` or `[2 x i64]` depending on size
                PassMode::Direct(ParamAttrs::NoUndef)
            }
        }
        // should be passed as `ptr`
        Ty::Func(_, _) => PassMode::Pointer(ParamAttrs::ptr_attrs(is_ret)),
        Ty::Named { fields, .. } => {
            let layout = ty_ctx.layout_of(ty);

            /* TODO: Better/correct HFA calculations */
            //     // Helper for computing `homogeneous_aggregate`, allowing a custom
            //     // starting offset (used below for handling variants).
            //     let from_fields_at = |layout: &Layout, start: u32| -> Result<(HomogeneousAggregate, Size), Heterogeneous> {
            //             let mut result = HomogeneousAggregate::NoData;
            //             let mut total = start;

            //             for (field, field_ty) in &layout.fields {
            //                 let field_layout = ty_ctx.layout_of(field_ty);
            //                 if field_layout.is_1zst() {
            //                     // No data here and no impact on layout, can be ignored.
            //                     // (We might be able to also ignore all aligned ZST but that's less clear.)
            //                     continue;
            //                 }

            //                 if total != layout.fields.offsets[field] {
            //                     // This field isn't just after the previous one we considered, abort.
            //                     return Err(Heterogeneous);
            //                 }

            //                 result = result.merge(field_layout.homogeneous_aggregate(cx)?)?;

            //                 // Keep track of the offset (without padding).
            //                 total += field_layout.size;
            //             }

            //             Ok((result, total))
            //         };

            //     let (mut result, mut total) = from_fields_at(&layout, 0)?;

            //     match &self.variants {
            //         Variants::Single { .. } | Variants::Empty => {}
            //         Variants::Multiple { variants, .. } => {
            //             // Treat enum variants like union members.
            //             // HACK(eddyb) pretend the `enum` field (discriminant)
            //             // is at the start of every variant (otherwise the gap
            //             // at the start of all variants would disqualify them).
            //             let variant_start = total;
            //             for variant_idx in variants.indices() {
            //                 let (variant_result, variant_total) =
            //                     from_fields_at(self.for_variant(cx, variant_idx), variant_start)?;

            //                 result = result.merge(variant_result)?;
            //                 total = total.max(variant_total);
            //             }
            //         }
            //     }

            //     // There needs to be no padding.
            //     if total != self.size {
            //         Err(Heterogeneous)
            //     } else {
            //         match result {
            //             HomogeneousAggregate::Homogeneous(_) => assert_ne!(total, 0),
            //             HomogeneousAggregate::NoData => assert_eq!(total, 0),
            //         }
            //         Ok(result)
            //     }

            if layout.is_zst() {
                // should be passed as no
                PassMode::Ignore
            } else if fields.len() <= 4 && fields.values().all(|f| f.ty == ty_ctx.float()) {
                // HFA
                // should be passed as `[N x double]` where `N` is the number of fields
                PassMode::Direct(ParamAttrs::NoUndef)
            } else if layout.size > 16 {
                // should be passed as `ptr`
                PassMode::Pointer(ParamAttrs::ptr_attrs(is_ret))
            } else {
                // should be passed as `i64` or `[2 x i64]` depending on size
                PassMode::Direct(ParamAttrs::NoUndef)
            }
        }
        Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
    };
    ParamAbi { ty, mode }
}
