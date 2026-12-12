use irs::ty::{Param, Ty, TyId};

use crate::{
    CodegenState,
    abi::{CCallConv, FuncSig, ParamAbi, ParamAttrs, PassMode},
};

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    pub fn func_sig_arm64(&self, params: &[Param], ret_ty: TyId) -> FuncSig {
        let params = params
            .iter()
            .map(|p| {
                if p.mutable {
                    let mode = PassMode::Pointer(
                        ParamAttrs::NoFree
                            | ParamAttrs::NonNull
                            | ParamAttrs::NoUndef
                            | ParamAttrs::Writable,
                    );
                    ParamAbi { ty: p.ty, mode }
                } else {
                    self.param_abi_arm64(p.ty)
                }
            })
            .collect();

        FuncSig {
            params,
            ret: self.param_abi_arm64(ret_ty),
        }
    }

    fn param_abi_arm64(&self, ty: TyId) -> ParamAbi {
        todo!()
        // if !ret.layout.is_aggregate() {
        //     if kind == AbiKind::DarwinPCS {
        //         // On Darwin, when returning an i8/i16, it must be sign-extended to 32 bits,
        //         // and likewise a u8/u16 must be zero-extended to 32-bits.
        //         // See also: <https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms#Pass-Arguments-to-Functions-Correctly>
        //         ret.extend_integer_width_to(32)
        //     }
        //     softfloat_float_abi(cx.target_spec(), ret);
        //     return;
        // }
        // if let Some(uniform) = is_homogeneous_aggregate(cx, ret) {
        //     ret.cast_to(uniform);
        //     return;
        // }
        // let size = ret.layout.size;
        // let bits = size.bits();
        // if bits <= 128 {
        //     ret.cast_to(Uniform::new(Reg::i64(), size));
        //     return;
        // }
        // ret.make_indirect();

        // let mode = match self.ty_ctx.get_ty(ty) {
        //     Ty::Int | Ty::UInt | Ty::Float => PassMode::Direct(ParamAttrs::NoUndef),
        //     Ty::Byte | Ty::Bool => PassMode::Direct(ParamAttrs::NoUndef | ParamAttrs::ZeroExt),
        //     Ty::Tuple(_) | Ty::Named { .. } => {
        //         let layout = self.ty_ctx.layout_of(ty);
        //         // TODO: Cast to int types?
        //         if layout.size == 8 {
        //             PassMode::Direct(ParamAttrs::NoUndef)
        //         } else if matches!(layout.size, 1 | 2 | 4) {
        //             PassMode::Direct(ParamAttrs::NoUndef | ParamAttrs::ZeroExt)
        //         } else {
        //             PassMode::Pointer(
        //                 ParamAttrs::NoFree
        //                     | ParamAttrs::NonNull
        //                     | ParamAttrs::NoUndef
        //                     | ParamAttrs::Writable,
        //             )
        //         }
        //     }
        //     Ty::Func(_, _) => PassMode::Pointer(
        //         ParamAttrs::NoFree
        //             | ParamAttrs::NonNull
        //             | ParamAttrs::NoUndef
        //             | ParamAttrs::Writable,
        //     ),
        //     Ty::Var(_) | Ty::IntVar(_) => panic!("ICE: Type variable in codegen"),
        // };
        // ParamAbi { ty, mode }
    }
}
