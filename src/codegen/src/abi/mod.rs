mod arm64;
pub mod patina;
mod sysv64;
mod x64;

use inkwell::{
    attributes::{Attribute, AttributeLoc},
    types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType},
    values::FunctionValue,
};

use irs::ty::{Param, Ty, TyContext, TyId};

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
    pub fn c(ty_ctx: &TyContext, target: Target, params: &[Param], ret_ty: TyId) -> FuncSig {
        match target {
            Target::X86_64WindowsMSVC | Target::X86_64WindowsGNU => {
                FuncSig::x64(ty_ctx, params, ret_ty)
            }
            Target::X86_64LinuxGNU => FuncSig::sysv64(ty_ctx, params, ret_ty),
            Target::Arm64WindowsMSVC | Target::Arm64Linux => {
                FuncSig::arm64(ty_ctx, params, ret_ty, false)
            }
            Target::Arm64Mac => FuncSig::arm64(ty_ctx, params, ret_ty, true),
        }
    }

    pub fn llvm_ty<'ctx>(
        &self,
        state: &CodegenState<'_, 'ctx>,
        with_env: bool,
    ) -> FunctionType<'ctx> {
        let indirect_ret = matches!(self.ret.mode, PassMode::Pointer(_));

        let param_count = self.params.len() + indirect_ret as usize + with_env as usize;
        let mut param_tys = Vec::with_capacity(param_count);

        if indirect_ret {
            param_tys.push(state.ty_ptr().into());
        }

        let param_ty_iter = self
            .params
            .iter()
            .filter_map(|param| param.llvm_ty(state).map(BasicMetadataTypeEnum::from));
        param_tys.extend(param_ty_iter);

        if with_env {
            param_tys.push(state.ty_ptr().into());
        }

        match self.ret.llvm_ty(state) {
            Some(ty) => ty.fn_type(&param_tys, false),
            None => state.ty_void().fn_type(&param_tys, false),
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

impl ParamAbi {
    fn llvm_ty<'ctx>(self, state: &CodegenState<'_, 'ctx>) -> Option<BasicTypeEnum<'ctx>> {
        match self.mode {
            PassMode::Ignore => None,
            PassMode::Direct(_) => Some(state.lower_ty(param.ty).into()),
            PassMode::Pointer(_) | PassMode::Stack(_) => Some(state.ty_ptr().into()),
        }

        todo!()
    }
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
    pub const IMMUT_PTR_ATTRS: Self = Self::NoFree
        .union(Self::NoAlias)
        .union(Self::NoUndef)
        .union(Self::NonNull)
        .union(Self::ReadOnly);
    pub const MUT_PTR_ATTRS: Self = Self::NoFree
        .union(Self::NoAlias)
        .union(Self::NoUndef)
        .union(Self::NonNull)
        .union(Self::Writable);

    pub fn ptr_attrs(is_mut: bool) -> Self {
        if is_mut {
            Self::MUT_PTR_ATTRS
        } else {
            Self::IMMUT_PTR_ATTRS
        }
    }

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
    // pub(crate) fn func_sig_closure(&mut self, params: &[Param], ret_ty: TyId) -> FuncSig {
    //     let mut base_sig = self.func_sig(params, ret_ty);
    //     base_sig.params.push(ParamAbi { ty: (), mode: () });
    // }

    pub fn func_sig_c(&self, params: &[Param], ret_ty: TyId) -> FuncSig {
        match self.target {
            Target::X86_64WindowsMSVC | Target::X86_64WindowsGNU => {
                FuncSig::x64(self.ty_ctx, params, ret_ty)
            }
            Target::X86_64LinuxGNU => FuncSig::sysv64(self.ty_ctx, params, ret_ty),
            Target::Arm64WindowsMSVC | Target::Arm64Linux => {
                FuncSig::arm64(self.ty_ctx, params, ret_ty, false)
            }
            Target::Arm64Mac => FuncSig::arm64(self.ty_ctx, params, ret_ty, true),
        }
    }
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
