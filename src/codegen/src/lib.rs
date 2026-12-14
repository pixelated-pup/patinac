//! Generates LLVM-IR and emits object files from the [`Mir`].
//!
//! The entry point to this crate is the [`Codegen`] type, and the [`codegen`][Codegen::codegen] method on it.
//! Use the [`create_ctx`] function to acquire a [`Context`] for use in [`Codegen::new`].

#![allow(
    clippy::unwrap_used,
    reason = "A large number of Inkwell functions return Results for error conditions we don't want to recover from"
)]

mod abi;
mod attrs;
mod config;
mod func;
mod funcs;

use inkwell::{
    AddressSpace, FloatPredicate, IntPredicate,
    basic_block::BasicBlock,
    builder::Builder,
    context::Context,
    llvm_sys::LLVMCallConv,
    module::{Linkage, Module},
    passes::PassBuilderOptions,
    targets::{
        FileType, InitializationConfig, Target as LLVMTarget, TargetMachine, TargetMachineOptions,
    },
    types::{BasicType, BasicTypeEnum, FloatType, FunctionType, IntType, PointerType, VoidType},
    values::{
        BasicMetadataValueEnum, BasicValue, BasicValueEnum, FloatValue, FunctionValue, IntValue,
        PointerValue,
    },
};

use ds::arena::SideArena;
use irs::{
    Package,
    mir::{Func, LocalId, Mir},
    ty::{DefId, FieldId, Param, Ty, TyContext, TyId},
};

use abi::FuncSig;

pub use config::*;

use crate::func::FuncContext;

struct CodegenState<'ext, 'ctx> {
    pkg: &'ext Package,
    mir: &'ext Mir,
    ty_ctx: &'ext TyContext,
    ctx: &'ctx Context,
    builder: Builder<'ctx>,
    module: Module<'ctx>,
    target: Target,
    funcs: SideArena<DefId, FunctionValue<'ctx>>,
}

/// # Panics
/// Will panic if `target` is not a valid LLVM target triple.
pub fn emit(
    pkg: &Package,
    mir: &Mir,
    ty_ctx: &TyContext,
    opt_level: OptLevel,
    mode: CodegenMode,
    target: Target,
) {
    let ctx = Context::create();
    CodegenState::new(pkg, mir, ty_ctx, &ctx, target).emit(opt_level, mode);
}

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    /// Creates a new [`Codegen`] for a package with the given name.
    ///
    /// # Panics
    /// Panics if the target machine could not be created.
    fn new(
        pkg: &'ext Package,
        mir: &'ext Mir,
        ty_ctx: &'ext TyContext,
        ctx: &'ctx Context,
        target: Target,
    ) -> Self {
        Self {
            pkg,
            mir,
            ty_ctx,
            ctx,
            builder: ctx.create_builder(),
            module: ctx.create_module(&pkg.name),
            target,
            funcs: SideArena::new(),
        }
    }

    /// # Panics
    /// Panics if any functions are invalid, or if writing to the output file fails.
    fn emit(&mut self, opt_level: OptLevel, mode: CodegenMode) {
        let mut func_ctxs = Vec::new();

        for def in self.ty_ctx.defs() {
            let ctx = FuncContext::new(self, def);
            self.funcs.insert(def, ctx.llvm_func);
            func_ctxs.push(FuncContext::new(self, def));
        }

        if let Some(main) = self.ty_ctx.main() {
            let i32_ty = self.ctx.i32_type();
            let ptr_ty = self.ctx.ptr_type(AddressSpace::default());
            let ty = i32_ty.fn_type(&[i32_ty.into(), ptr_ty.into()], false);
            let func = self.module.add_function("main", ty, None);
            func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);

            self.builder
                .position_at_end(self.ctx.append_basic_block(func, ""));
            self.build_call(self.funcs[main], &[]);
            self.builder
                .build_return(Some(&i32_ty.const_zero()))
                .unwrap();

            assert!(func.verify(true));
        }

        for ctx in func_ctxs {
            ctx.emit_func_body();
        }

        self.module.verify().unwrap();

        LLVMTarget::initialize_all(&InitializationConfig::default());
        let triple = self.target.triple();
        let target_machine = LLVMTarget::from_triple(&triple)
            .unwrap()
            .create_target_machine_from_options(&triple, TargetMachineOptions::default())
            .unwrap();

        self.module
            .set_data_layout(&target_machine.get_target_data().get_data_layout());
        self.module.set_triple(&self.target.triple());

        self.module
            .run_passes(
                &opt_level.opt_string(),
                &target_machine,
                PassBuilderOptions::create(),
            )
            .unwrap();

        match mode {
            CodegenMode::IRDump => self.module.print_to_stderr(),
            CodegenMode::Emit(path) => {
                target_machine
                    .write_to_file(&self.module, FileType::Object, &path)
                    .unwrap();
            }
            CodegenMode::Silent => {}
        }
    }
}
