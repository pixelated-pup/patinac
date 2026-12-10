use inkwell::{
    attributes::{Attribute, AttributeLoc},
    types::{BasicMetadataTypeEnum, BasicType, FunctionType},
    values::FunctionValue,
};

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
        let indirect_ret = matches!(self.ret.mode, PassMode::Pointer(_));

        let mut param_tys = Vec::with_capacity(self.params.len() + indirect_ret as usize);

        if indirect_ret {
            param_tys.push(state.ptr_ty().into());
        }

        param_tys.extend(self.params.iter().filter_map(|param| match param.mode {
            PassMode::Ignore => None::<BasicMetadataTypeEnum<'_>>,
            PassMode::Direct(_) => Some(state.lower_ty(param.ty).into()),
            PassMode::Pointer(_) | PassMode::Stack(_) => Some(state.ptr_ty().into()),
        }));

        match self.ret.mode {
            PassMode::Ignore | PassMode::Pointer(_) => state.void_ty().fn_type(&param_tys, false),
            PassMode::Direct(_) => state.lower_ty(self.ret.ty).fn_type(&param_tys, false),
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
    /// In register.
    Direct(ParamAttrs),
    /// Indirectly via a pointer.
    Pointer(ParamAttrs),
    /// Indirectly via a stack offset. Invalid for return types.
    Stack(ParamAttrs),
}

bitflags::bitflags! {
    /// LLVM attributes that may be used on parameters or return types.
    #[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
    pub struct ParamAttrs: u16 {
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

impl ParamAttrs {
    pub fn apply<'ctx>(
        self,
        state: &CodegenState<'_, 'ctx>,
        func: FunctionValue<'ctx>,
        loc: AttributeLoc,
    ) {
        // let deref = this.pointee_size.bytes();
        // if deref != 0 {
        //     if self.contains(ParamAttrs::NonNull) {
        //         attrs.push(llvm::CreateDereferenceableAttr(cx.llcx, deref));
        //     } else {
        //         attrs.push(llvm::CreateDereferenceableOrNullAttr(cx.llcx, deref));
        //     }
        //     self -= ParamAttrs::NonNull;
        // }

        for attr in self.iter() {
            let attr = match attr {
                Self::CapturesNone => todo!(),
                Self::CapturesAddress => todo!(),
                Self::CapturesReadOnly => todo!(),
                Self::NoAlias => state.noalias(),
                Self::NonNull => state.nonnull(),
                Self::ReadOnly => state.readonly(),
                Self::NoUndef => state.noundef(),
                Self::Writable => state.writeable(),
                _ => continue,
            };
            func.add_attribute(loc, attr);
        }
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
                    PassMode::Pointer(ParamAttrs::empty())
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
                PassMode::Direct(ParamAttrs::NoUndef)
            }
            Ty::Tuple(field_tys) => {
                if field_tys.is_empty() {
                    PassMode::Ignore
                } else if field_tys.len() == 1 {
                    let ty = field_tys.values().next().unwrap();
                    self.get_pass_mode(*ty, ret)
                } else {
                    PassMode::Pointer(())
                }
            }
            Ty::Func(_, _) => PassMode::Pointer(ParamAttrs::NonNull | ParamAttrs::NoUndef),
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
