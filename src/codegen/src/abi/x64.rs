use irs::ty::{Param, Ty, TyContext, TyId};

use crate::abi::{FuncSig, ParamAbi, ParamAttrs, PassMode};

impl FuncSig {
    pub fn x64(ty_ctx: &TyContext, params: &[Param], ret_ty: TyId) -> Self {
        let params = params
            .iter()
            .map(|p| {
                if p.mutable {
                    let mode = PassMode::Pointer(ParamAttrs::MUT_PTR_ATTRS);
                    ParamAbi { ty: p.ty, mode }
                } else {
                    param_abi(ty_ctx, p.ty, false)
                }
            })
            .collect();

        FuncSig {
            params,
            ret: param_abi(ty_ctx, ret_ty, true),
        }
    }
}

fn param_abi(ty_ctx: &TyContext, ty: TyId, is_ret: bool) -> ParamAbi {
    let mode = match ty_ctx.ty(ty) {
        // should be passed as `i64` or `double` depending on type
        Ty::Int | Ty::UInt | Ty::Float => PassMode::Direct(ParamAttrs::NoUndef),
        // should be passed as `i8`
        Ty::Byte | Ty::Bool => PassMode::Direct(ParamAttrs::NoUndef | ParamAttrs::ZeroExt),
        Ty::Tuple(_) | Ty::Named { .. } => {
            let layout = ty_ctx.layout_of(ty);
            if layout.size == 8 {
                // TODO: Cast to int type?
                // should be passed as `i64`
                PassMode::Direct(ParamAttrs::NoUndef)
            } else if matches!(layout.size, 1 | 2 | 4) {
                // TODO: Cast to int type?
                // should be passed as `i8`, `i16`, or `i32` depending on size
                PassMode::Direct(ParamAttrs::NoUndef | ParamAttrs::ZeroExt)
            } else {
                // should be passed as `ptr`
                PassMode::Pointer(ParamAttrs::ptr_attrs(is_ret))
            }
        }
        // should be passed as `ptr`
        Ty::Func(_, _) => PassMode::Pointer(ParamAttrs::ptr_attrs(is_ret)),
        Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
    };
    ParamAbi { ty, mode }
}
