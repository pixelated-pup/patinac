use irs::ty::{Param, TyContext, TyId};

use crate::abi::FuncSig;

impl FuncSig {
    pub fn patina(ty_ctx: &TyContext, params: &[Param], ret_ty: TyId, needs_env: bool) -> Self {
        // TODO: Proper patina calling convention.
        Self {
            needs_env,
            ..Self::sysv64(ty_ctx, params, ret_ty)
        }
    }
}
