use inkwell::types::{BasicMetadataTypeEnum, BasicType, FunctionType};

use irs::ty::{Param, Ty, TyId};

use crate::CodegenState;

/// The ABI signature of a function.
#[derive(Debug)]
pub struct FuncAbi {
    /// The function's parameters.
    pub params: Vec<ParamAbi>,
    /// The function's return type.
    pub ret: ParamAbi,
}

impl FuncAbi {
    pub fn llvm_ty<'ctx>(&self, state: &CodegenState<'_, 'ctx>) -> FunctionType<'ctx> {
        // This capacity calculation is approximate.
        let mut param_tys: Vec<BasicMetadataTypeEnum<'_>> = Vec::with_capacity(
            self.params.len()
                + if let PassMode::Pointer(_) = self.ret.mode {
                    1
                } else {
                    0
                },
        );

        if let PassMode::Pointer(_) = self.ret.mode {
            param_tys.push(state.ptr_ty().into());
        }

        for param in &self.params {
            // Note that the exact number of arguments pushed here is carefully synchronized with
            // code all over the place, both in the codegen_llvm and codegen_ssa crates. That's how
            // other code then knows which LLVM argument(s) correspond to the n-th Rust argument.
            match param.mode {
                PassMode::Ignore => {}
                PassMode::Direct(_) => param_tys.push(state.lower_ty(param.ty).into()),
                PassMode::Pair { a_ty, b_ty, .. } => {
                    param_tys.push(state.lower_ty(a_ty).into());
                    param_tys.push(state.lower_ty(b_ty).into());
                }
                PassMode::Pointer(_) | PassMode::Stack(_) => param_tys.push(state.ptr_ty().into()),
            }
        }

        match self.ret.mode {
            PassMode::Ignore | PassMode::Pointer(_) => state.void_ty().fn_type(&param_tys, false),
            PassMode::Direct(_) | PassMode::Pair { .. } => {
                state.lower_ty(self.ret.ty).fn_type(&param_tys, false)
            }
            PassMode::Stack(_) => panic!("ICE: Stack pass mode is not valid for return types"),
        }
    }
}

/// ABI information for a single parameter or return type.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub struct ParamAbi {
    /// It's Patina type. Primarily used for getting it's layout.
    pub ty: TyId,
    /// How it should be passed/returned.
    pub mode: PassMode,
}

/// How a parameter or return type should be passed.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum PassMode {
    /// Don't pass it. Used for ZSTs with the Patina ABI.
    Ignore,
    /// Register.
    Direct(ArgAttrs),
    /// Split across two registers.
    Pair {
        a_ty: TyId,
        a_attrs: ArgAttrs,
        b_ty: TyId,
        b_attrs: ArgAttrs,
    },
    /// Indirectly via a pointer.
    Pointer(ArgAttrs),
    /// Indirectly via a stack offset. Invalid for return types.
    Stack(ArgAttrs),
}

bitflags::bitflags! {
    /// LLVM attributes that may be used on parameters or return types.
    #[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
    pub struct ArgAttrs: u16 {
        const CapturesNone     = 0b111;
        const CapturesAddress  = 0b110;
        const CapturesReadOnly = 0b100;
        const NoAlias  = 1 << 3;
        const NonNull  = 1 << 4;
        const ReadOnly = 1 << 5;
        // const InReg    = 1 << 6; ?
        const NoUndef  = 1 << 7;
        const Writable = 1 << 8;
        // const NoFree   = 1 << 9; ?
    }
}

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    pub(crate) fn get_func_abi(&mut self, params: &[Param], ret_ty: TyId, env: bool) -> FuncAbi {
        // let mut param_tys: Vec<_> = params
        //     .iter()
        //     .filter_map(|p| {
        //         if self.ty_ctx.is_zst(p.ty) {
        //             None // Skip passing ZSTs.
        //         } else if p.mutable || self.ty_ctx.is_indirect(p.ty) {
        //             Some(self.ptr_ty().into()) // Pass by pointer for mutable parameters or indirect types.
        //         } else {
        //             Some(self.lower_ty(p.ty).into()) // Pass by value otherwise.
        //         }
        //     })
        //     .collect();

        let params = params
            .iter()
            .map(|p| {
                let mode = if p.mutable {
                    PassMode::Pointer(ArgAttrs::empty())
                } else {
                    self.get_pass_mode(p.ty, false)
                };
                ParamAbi { ty: p.ty, mode }
            })
            .collect();

        let ret = ParamAbi {
            ty: ret_ty,
            mode: self.get_pass_mode(ret_ty, true),
        };

        FuncAbi { params, ret }
    }

    fn get_pass_mode(&self, ty: TyId, ret: bool) -> PassMode {
        match self.ty_ctx.get_ty(ty) {
            Ty::Int | Ty::UInt | Ty::Byte | Ty::Float | Ty::Bool => {
                PassMode::Direct(ArgAttrs::NoUndef)
            }
            Ty::Tuple(field_tys) => {
                if field_tys.is_empty() {
                    PassMode::Ignore
                } else if field_tys.len() == 1 {
                    let ty = field_tys.values().next().unwrap();
                    self.get_pass_mode(*ty, ret)
                } else {
                    todo!()
                }
            }
            Ty::Func(_, _) => PassMode::Pointer(ArgAttrs::NonNull | ArgAttrs::NoUndef),
            Ty::Named {
                ident,
                opaque,
                fields,
                ctor,
                module,
            } => todo!(),
            Ty::Var(ty_id) => todo!(),
            Ty::IntVar(ty_id) => todo!(),
        }
    }
}
