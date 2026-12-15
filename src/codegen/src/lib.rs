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
mod builder;
mod config;
mod func;

use inkwell::{
    context::Context,
    llvm_sys::LLVMCallConv,
    module::{Linkage, Module},
    passes::PassBuilderOptions,
    targets::{FileType, InitializationConfig, Target as LLVMTarget, TargetMachineOptions},
    values::FunctionValue,
};

use ds::arena::SideArena;
use irs::{
    Package,
    mir::Mir,
    ty::{DefId, TyContext},
};

use abi::FuncSig;

pub use config::*;

use crate::{builder::Builder, func::FuncContext};

struct CodegenState<'ext, 'ctx> {
    pkg: &'ext Package,
    mir: &'ext Mir,
    ty_ctx: &'ext TyContext,
    ctx: &'ctx Context,
    module: Module<'ctx>,
    target: Target,
    funcs: SideArena<DefId, (FunctionValue<'ctx>, FuncSig)>,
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
            module: ctx.create_module(&pkg.name),
            target,
            funcs: SideArena::new(),
        }
    }

    /// # Panics
    /// Panics if any functions are invalid, or if writing to the output file fails.
    fn emit(&mut self, opt_level: OptLevel, mode: CodegenMode) {
        for def in self.ty_ctx.defs() {
            let def_info = self.ty_ctx.def(def);
            let name = mangle::func_symbol(self.pkg, self.ty_ctx, def);
            let func_sig = FuncSig::patina(self.ty_ctx, &def_info.params, def_info.ret_ty, false);
            let llvm_func = self.add_func(&name, &func_sig, Linkage::Internal);
            self.funcs.insert(def, (llvm_func, func_sig));
        }

        let builder = Builder::new(self);

        if let Some(main) = self.ty_ctx.main() {
            let i32 = builder.ty_i32();
            let ty = i32.fn_type(&[i32.into(), builder.ty_ptr().into()], false);
            let func = self.module.add_function("main", ty, None);
            func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);

            builder.position_after(builder.add_block(func));

            let (func, func_sig) = &self.funcs[main];
            builder.call(*func, Some(func_sig), &[]);

            builder.ret(i32.const_zero());

            assert!(func.verify(true));
        }

        for def in self.ty_ctx.defs() {
            let func_ctx = FuncContext::new(self, &builder, def);
            func_ctx.emit_func_body();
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
