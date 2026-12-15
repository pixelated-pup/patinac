mod arm64;
pub mod patina;
mod sysv64;
mod x64;

use inkwell::{
    attributes::AttributeLoc,
    types::{BasicMetadataTypeEnum, BasicType, BasicTypeEnum, FunctionType},
};

use irs::ty::{Param, Ty, TyContext, TyId};

use crate::{CodegenState, attrs::AttrTarget, builder::Builder, config::Target};

/// The signature of a function with full ABI information.
#[derive(Debug)]
pub struct FuncSig {
    /// The function's parameters.
    pub params: Vec<ParamAbi>,
    /// The function's return type.
    pub ret: ParamAbi,
    /// Whether this function must accept a closure environment.
    pub needs_env: bool,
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

    pub fn llvm_ty<'ctx>(&self, builder: &Builder<'_, 'ctx>) -> FunctionType<'ctx> {
        let indirect_ret = matches!(self.ret.mode, PassMode::Pointer(_));

        let param_count = self.params.len() + indirect_ret as usize + self.needs_env as usize;
        let mut param_tys = Vec::with_capacity(param_count);

        if indirect_ret {
            param_tys.push(builder.ty_ptr().into());
        }

        let param_ty_iter = self
            .params
            .iter()
            .filter_map(|param| param.llvm_ty(builder).map(BasicMetadataTypeEnum::from));
        param_tys.extend(param_ty_iter);

        if self.needs_env {
            param_tys.push(builder.ty_ptr().into());
        }

        match self.ret.llvm_ty(builder) {
            Some(ty) => ty.fn_type(&param_tys, false),
            None => builder.ty_void().fn_type(&param_tys, false),
        }
    }

    pub fn apply_attrs<'ctx>(&self, state: &CodegenState<'_, 'ctx>, target: &impl AttrTarget) {
        let ret_layout = state.ty_ctx.layout_of(self.ret.ty);
        if ret_layout.uninhabited {
            target.add_attr(AttributeLoc::Function, state.noreturn());
        }
        target.add_attr(AttributeLoc::Function, state.nounwind());

        let mut i = 0;
        let mut apply = |attrs: ParamAttrs| {
            attrs.apply(state, target, AttributeLoc::Param(i));
            i += 1;
            i - 1
        };

        match self.ret.mode {
            PassMode::Direct(attrs) => attrs.apply(state, target, AttributeLoc::Return),
            PassMode::Pointer(attrs) => {
                let i = apply(attrs);
                target.add_attr(AttributeLoc::Param(i), state.align(ret_layout.align));
                target.add_attr(AttributeLoc::Param(i), state.sret(ret_layout.size));
                target.add_attr(AttributeLoc::Param(i), state.writeable());
            }
            _ => {}
        }

        for param in &self.params {
            match param.mode {
                PassMode::Ignore => {}
                PassMode::Direct(attrs) | PassMode::Cast(_, attrs) => {
                    apply(attrs);
                }
                PassMode::Pointer(attrs) => {
                    let i = apply(attrs);
                    let layout = state.ty_ctx.layout_of(param.ty);
                    target.add_attr(AttributeLoc::Param(i), state.align(layout.align));
                }
                PassMode::Stack(attrs) => {
                    let i = apply(attrs);
                    let layout = state.ty_ctx.layout_of(param.ty);
                    target.add_attr(AttributeLoc::Param(i), state.align(layout.align));
                    target.add_attr(AttributeLoc::Param(i), state.byval(layout.size));
                }
            }
        }
    }
}

/// ABI information for a single parameter or return type.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
struct ParamAbi {
    /// It's Patina type. Primarily used for getting it's layout.
    ty: TyId,
    /// How it should be passed/returned.
    mode: PassMode,
}

impl ParamAbi {
    fn llvm_ty<'ctx>(self, builder: &Builder<'_, 'ctx>) -> Option<BasicTypeEnum<'ctx>> {
        match self.mode {
            PassMode::Ignore => None,
            PassMode::Direct(_) => match builder.ty_ctx.ty(self.ty) {
                Ty::Int | Ty::UInt => Some(builder.ty_i64().into()),
                Ty::Byte => Some(builder.ty_i8().into()),
                Ty::Float => Some(builder.ty_double().into()),
                Ty::Bool => Some(builder.ty_bool().into()),
                Ty::Ptr => Some(builder.ty_ptr().into()),
                Ty::Tuple(_) | Ty::Func(_, _) | Ty::Named { .. } => {
                    panic!("only scalar types can be passed directly")
                }
                Ty::Var(_) | Ty::IntVar(_) => panic!("type variable in codegen"),
            },
            PassMode::Cast(cast, _) => Some(cast.llvm_ty(builder)),
            PassMode::Pointer(_) | PassMode::Stack(_) => Some(builder.ty_ptr().into()),
        }
    }
}

/// How a parameter or return type should be passed.
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
pub enum PassMode {
    /// Don't pass it. Used for ZSTs with the Patina ABI.
    Ignore,
    /// In register. Only valid for scalar types.
    Direct(ParamAttrs),
    /// In register after performing a cast.
    Cast(Cast, ParamAttrs),
    /// Indirectly via a pointer.
    Pointer(ParamAttrs),
    /// Indirectly via a stack offset. Invalid for return types.
    Stack(ParamAttrs),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
enum Cast {
    Pair {
        reg_a: RegKind,
        reg_b: RegKind,
    },
    Array {
        reg: RegKind,
        count: u32,
        is_consecutive: bool,
    },
}

impl Cast {
    fn pair(reg_a: RegKind, reg_b: RegKind) -> Cast {
        Self::Pair { reg_a, reg_b }
    }

    fn single(reg: RegKind) -> Self {
        Self::Array {
            reg,
            count: 1,
            is_consecutive: false,
        }
    }

    fn array(reg: RegKind, count: u32) -> Self {
        Self::Array {
            reg,
            count,
            is_consecutive: false,
        }
    }

    fn consecutive(reg: RegKind, count: u32) -> Self {
        Self::Array {
            reg,
            count,
            is_consecutive: true,
        }
    }

    fn llvm_ty<'ctx>(self, builder: &Builder<'_, 'ctx>) -> BasicTypeEnum<'ctx> {
        match self {
            Self::Pair { reg_a, reg_b, .. } => {
                let ty_a = reg_a.llvm_ty(builder);
                let ty_b = reg_b.llvm_ty(builder);
                builder.ty_struct(&[ty_a, ty_b]).into()
            }
            Self::Array {
                reg,
                count,
                is_consecutive,
                ..
            } => {
                let reg_ty = reg.llvm_ty(builder);
                if count == 1 && !is_consecutive {
                    reg_ty
                } else {
                    reg_ty.array_type(count).into()
                }
            }
        }
    }
}

#[derive(Copy, Clone, PartialEq, Eq, Hash, Debug)]
pub enum RegKind {
    Int,
    Float,
}

impl RegKind {
    fn llvm_ty<'ctx>(&self, builder: &Builder<'_, 'ctx>) -> BasicTypeEnum<'ctx> {
        match self {
            Self::Int => builder.ty_i64().into(),
            Self::Float => builder.ty_double().into(),
        }
    }
}

bitflags::bitflags! {
    /// LLVM attributes that may be used on parameters or return types.
    #[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
    struct ParamAttrs: u16 {
        const CapturesNone     = 0b111;
        const CapturesAddress  = 0b110;
        const CapturesReadOnly = 0b100;
        const NoFree   = 1 << 3;
        const NoAlias  = 1 << 4;
        const NoUndef  = 1 << 5;
        const NonNull  = 1 << 6;
        const ReadOnly = 1 << 7;
        const Writable = 1 << 8;
        const ZeroExt  = 1 << 9;
        // const InReg    = 1 << 10; ?
    }
}

impl ParamAttrs {
    const IMMUT_PTR_ATTRS: Self = Self::NoFree
        .union(Self::NoAlias)
        .union(Self::NoUndef)
        .union(Self::NonNull)
        .union(Self::ReadOnly);
    const MUT_PTR_ATTRS: Self = Self::NoFree
        .union(Self::NoAlias)
        .union(Self::NoUndef)
        .union(Self::NonNull)
        .union(Self::Writable);

    fn ptr_attrs(is_mut: bool) -> Self {
        if is_mut {
            Self::MUT_PTR_ATTRS
        } else {
            Self::IMMUT_PTR_ATTRS
        }
    }

    fn apply<'ctx>(
        self,
        state: &CodegenState<'_, 'ctx>,
        target: &impl AttrTarget,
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
            target.add_attr(loc, attr);
        }
    }
}
