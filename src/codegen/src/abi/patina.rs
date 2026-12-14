use irs::ty::{Param, Ty, TyContext, TyId};

use crate::abi::{FuncSig, ParamAbi, ParamAttrs, PassMode};

impl FuncSig {
    pub fn patina(ty_ctx: &TyContext, params: &[Param], ret_ty: TyId, needs_env: bool) -> Self {
        // TODO: Proper patina calling convention.
        Self {
            needs_env,
            ..Self::sysv64(ty_ctx, params, ret_ty)
        }
    }
}

fn param_abi(ty_ctx: &TyContext, ty: TyId) -> ParamAbi {
    todo!()

    //     match self.ty_ctx.get_ty(ty) {
    //         Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool => {
    //             PassMode::Direct(ParamAttrs::NoUndef)
    //         }
    //         Ty::Tuple(field_tys) => {
    //             if field_tys.is_empty() {
    //                 PassMode::Ignore
    //             } else if field_tys.len() == 1 {
    //                 let ty = field_tys.values().next().unwrap();
    //                 self.get_pass_mode(*ty, ret)
    //             } else {
    //                 PassMode::Pointer(())
    //             }
    //         }
    //         Ty::Func(_, _) => PassMode::Pointer(ParamAttrs::NonNull | ParamAttrs::NoUndef),
    //         Ty::Named {
    //             ident,
    //             opaque,
    //             fields,
    //             ctor,
    //             module,
    //         } => todo!(),
    //         Ty::Var(ty_id) => todo!(),
    //         Ty::IntVar(ty_id) => todo!(),
    //     }
}
