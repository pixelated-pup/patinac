mod build;
mod expr;
mod ty;

use inkwell::{
    llvm_sys::LLVMCallConv,
    module::Linkage,
    values::{FunctionValue, PointerValue},
};

use ds::arena::SideArena;
use irs::{
    mir::{Func, LocalId},
    ty::DefId,
};

use crate::{CodegenState, abi::FuncSig};

pub struct FuncContext<'st, 'ext, 'ctx> {
    pub state: &'st CodegenState<'ext, 'ctx>,
    pub func_sig: FuncSig,
    pub mir_func: &'ext Func,
    pub llvm_func: FunctionValue<'ctx>,
    pub locals: SideArena<LocalId, PointerValue<'ctx>>,
}

impl<'st, 'ext, 'ctx> FuncContext<'st, 'ext, 'ctx> {
    pub fn new(state: &'st CodegenState<'ext, 'ctx>, def: DefId) -> Self {
        let name = mangle::func_symbol(state.pkg, state.ty_ctx, def);

        let def_info = state.ty_ctx.def(def);
        let func_sig = FuncSig::patina(state.ty_ctx, &def_info.params, def_info.ret_ty, false);

        let mir_func = state.mir.func(def);

        let llvm_func = state.add_func(&name, &func_sig, Linkage::Internal);

        Self {
            state,
            func_sig,
            mir_func,
            llvm_func,
            locals: SideArena::new(),
        }
    }

    pub fn emit_func_body(&mut self) {
        let setup_block = self.state.ctx.append_basic_block(self.llvm_func, "");
        self.state.builder.position_at_end(setup_block);

        // Set up allocations for the locals.
        let mut args = self.llvm_func.get_param_iter();

        // First local is the return place.
        let ret_place = func.ret_place();
        if self.ty_ctx.is_indirect(self.ty_ctx.def(def).ret_ty) {
            self.vars
                .insert(ret_place, args.next().unwrap().into_pointer_value());
        } else {
            let alloc = self.build_local_alloca(func, ret_place);
            self.vars.insert(ret_place, alloc);
        }

        // The rest of the locals are either parameters, temporaries, or variables.
        for (local, info) in func.locals.iter().skip(1) {
            // We don't actually pass or allocate ZSTs.
            if self.ty_ctx.is_zst(info.ty) {
                continue;
            }

            let ptr = match args.next() {
                Some(arg) if info.mutable || self.ty_ctx.is_indirect(info.ty) => {
                    // Mutable or indirect-type parameters are already pointers.
                    arg.into_pointer_value()
                }
                Some(arg) => {
                    // Immutable, direct-type parameters need local allocations created.
                    let alloc = self.build_local_alloca(func, local);
                    self.build_store(info.ty, alloc, arg);
                    alloc
                }
                None => self.build_local_alloca(func, local),
            };

            self.vars.insert(local, ptr);
        }

        self.emit_blocks(def);

        assert!(llvm_func.verify(true));
    }
}

impl<'ext, 'ctx> CodegenState<'ext, 'ctx> {
    #[expect(clippy::as_conversions, reason = "accessing enum discriminant")]
    pub fn add_func(&self, name: &str, abi: &FuncSig, linkage: Linkage) -> FunctionValue<'ctx> {
        let func = self
            .module
            .add_function(name, abi.llvm_ty(self), Some(linkage));
        func.set_call_conventions(LLVMCallConv::LLVMCCallConv as u32);
        func.as_global_value().set_unnamed_addr(true);
        abi.apply_attrs(self, &func);
        func
    }
}
