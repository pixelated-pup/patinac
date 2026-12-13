mod arm64;
mod sysv64;
mod x64;

use inkwell::{
    attributes::{Attribute, AttributeLoc},
    types::{BasicMetadataTypeEnum, BasicType, FunctionType},
    values::FunctionValue,
};

use irs::ty::{Param, Ty, TyId};

use crate::{CodegenState, config::Target};

/// The signature of a function with full ABI information.
#[derive(Debug)]
pub struct FuncSig {
    /// The function's parameters.
    pub params: Vec<ParamAbi>,
    /// The function's return type.
    pub ret: ParamAbi,
}

impl FuncSig {
    pub fn llvm_ty<'ctx>(&self, state: &CodegenState<'_, 'ctx>) -> FunctionType<'ctx> {
        let indirect_ret = matches!(self.ret.mode, PassMode::Pointer(_));

        let mut param_tys = Vec::with_capacity(self.params.len() + indirect_ret as usize);

        if indirect_ret {
            param_tys.push(state.ty_ptr().into());
        }

        param_tys.extend(self.params.iter().filter_map(|param| match param.mode {
            PassMode::Ignore => None::<BasicMetadataTypeEnum<'_>>,
            PassMode::Direct(_) => Some(state.lower_ty(param.ty).into()),
            PassMode::Pointer(_) | PassMode::Stack(_) => Some(state.ty_ptr().into()),
        }));

        match self.ret.mode {
            PassMode::Ignore | PassMode::Pointer(_) => state.ty_void().fn_type(&param_tys, false),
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
        const NoFree   = 1 << 9;
        const NoAlias  = 1 << 3;
        const NoUndef  = 1 << 7;
        const NonNull  = 1 << 4;
        const ReadOnly = 1 << 5;
        // const InReg    = 1 << 6; ?
        const Writable = 1 << 8;
        const ZeroExt  = 1 << 10;
    }
}

impl ParamAttrs {
    pub const DEFAULT_PTR_ATTRS: Self = Self::NoFree
        .union(Self::NonNull)
        .union(Self::NoUndef)
        .union(Self::Writable);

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
                Self::NoFree => state.nofree(),
                Self::NoAlias => state.noalias(),
                Self::NoUndef => state.noundef(),
                Self::NonNull => state.nonnull(),
                Self::ReadOnly => state.readonly(),
                Self::Writable => state.writeable(),
                Self::ZeroExt => state.zeroext(),
                _ => continue,
            };
            func.add_attribute(loc, attr);
        }
    }
}

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    pub fn func_sig(&self, params: &[Param], ret_ty: TyId) -> FuncSig {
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

        FuncSig { params, ret }
    }

    // pub(crate) fn func_sig_closure(&mut self, params: &[Param], ret_ty: TyId) -> FuncSig {
    //     let mut base_sig = self.func_sig(params, ret_ty);
    //     base_sig.params.push(ParamAbi { ty: (), mode: () });
    // }

    pub fn func_sig_c(&self, params: &[Param], ret_ty: TyId) -> FuncSig {
        match self.target.c_call_conv() {
            CCallConv::SysV64 => self.func_sig_sysv64(params, ret_ty),
            CCallConv::X64 => self.func_sig_x64(params, ret_ty),
            CCallConv::ARM64 => self.func_sig_arm64(params, ret_ty),
        }
    }

    // fn get_pass_mode(&self, ty: TyId, ret: bool) -> PassMode {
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
    // }
}

/// The different C calling conventions used across targets.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum CCallConv {
    //Patina,
    /// https://gitlab.com/x86-psABIs/x86-64-ABI
    SysV64,
    /// https://learn.microsoft.com/en-us/cpp/build/x64-calling-convention
    X64,
    /// https://github.com/ARM-software/abi-aa/blob/main/aapcs64/aapcs64.rst
    /// MacOS specifics: https://developer.apple.com/documentation/xcode/writing-arm64-code-for-apple-platforms
    /// Windows specifics: https://learn.microsoft.com/en-us/cpp/build/arm64-windows-abi-conventions
    ARM64,
}

impl Target {
    /// Returns the C calling convention used on this target.
    pub const fn c_call_conv(self) -> CCallConv {
        match self {
            Self::X86_64WindowsMSVC | Self::X86_64WindowsGNU => CCallConv::X64,
            Self::Arm64WindowsMSVC => CCallConv::ARM64,
            Self::X86_64LinuxGNU => CCallConv::SysV64,
            Self::Arm64Linux => CCallConv::ARM64, // verify
            Self::Arm64Mac => CCallConv::ARM64,   // verify
        }
    }
}
