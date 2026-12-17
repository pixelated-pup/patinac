use irs::ty::{Param, Ty, TyContext, TyId};

use crate::abi::{Cast, FuncSig, ParamAbi, ParamAttrs, PassMode, RegKind};

impl FuncSig {
    /// https://learn.microsoft.com/en-us/cpp/build/x64-calling-convention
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
            needs_env: false,
        }
    }
}

fn param_abi(ty_ctx: &TyContext, ty: TyId, is_ret: bool) -> ParamAbi {
    let mode = match ty_ctx.ty(ty) {
        Ty::Int | Ty::UInt | Ty::Float | Ty::Ptr => PassMode::Direct(ParamAttrs::NoUndef),
        Ty::Byte | Ty::Bool => PassMode::Direct(ParamAttrs::NoUndef | ParamAttrs::ZeroExt),
        Ty::Tuple(_) | Ty::Named { .. } => {
            if let size @ (1 | 2 | 4 | 8) = ty_ctx.layout_of(ty).size {
                PassMode::Cast(Cast::single(RegKind::Int(size)), ParamAttrs::empty())
            } else {
                PassMode::Pointer(ParamAttrs::ptr_attrs(is_ret))
            }
        }
        Ty::Func(_, _) => PassMode::Pointer(ParamAttrs::ptr_attrs(is_ret)),
        Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
    };
    ParamAbi { ty, mode }
}
