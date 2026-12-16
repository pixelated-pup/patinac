mod expr;

use inkwell::{
    basic_block::BasicBlock,
    values::{FunctionValue, PointerValue},
};

use ds::arena::SideArena;
use irs::{
    mir::{Func, Local, LocalId, Mir},
    ty::{DefId, TyContext},
};

use crate::{
    abi::{FuncSig, PassMode},
    builder::Builder,
};

pub struct FuncContext<'funcs, 'bld, 'ext, 'm, 'ctx> {
    pub bldr: &'bld Builder<'ext, 'm, 'ctx>,
    funcs: &'funcs SideArena<DefId, (FunctionValue<'ctx>, FuncSig)>,
    pub func_sig: &'funcs FuncSig,
    pub mir_func: &'ext Func,
    pub llvm_func: FunctionValue<'ctx>,
    pub locals: SideArena<LocalId, PointerValue<'ctx>>,
    pub ret_block: BasicBlock<'ctx>,
}

impl<'funcs, 'bld, 'ext, 'm, 'ctx> FuncContext<'funcs, 'bld, 'ext, 'm, 'ctx> {
    pub fn new(
        bldr: &'bld Builder<'ext, 'm, 'ctx>,
        mir: &'ext Mir,
        funcs: &'funcs SideArena<DefId, (FunctionValue<'ctx>, FuncSig)>,
        def: DefId,
    ) -> Self {
        let mir_func = mir.func(def);
        let (llvm_func, ref func_sig) = funcs[def];
        // TODO: Emit epilogue
        Self {
            bldr,
            funcs,
            func_sig,
            mir_func,
            llvm_func,
            locals: SideArena::new(),
            ret_block: (),
        }
    }

    fn emit_prologue(
        bldr: &'bld Builder<'ext, 'm, 'ctx>,
        func_sig: &FuncSig,
        mir_func: &Func,
        llvm_func: FunctionValue<'ctx>,
        locals: &mut SideArena<LocalId, PointerValue<'ctx>>,
    ) -> BasicBlock<'ctx> {
        let build_alloca = |local: Local| {
            let name = match local.ident {
                Some(ident) => &ident.str(),
                None => "",
            };
            bldr.alloca(local.ty, name)
        };

        let block = bldr.add_block(llvm_func);
        bldr.position_after(block);

        let mut args = llvm_func.get_param_iter();
        let mut next_arg = || args.next().unwrap();
        let mut locals_iter = mir_func.locals.iter();

        let (ret_place, &ret_info) = locals_iter.next().unwrap();
        if let PassMode::Pointer(_) = func_sig.ret.mode {
            locals.insert(ret_place, next_arg().into_pointer_value());
        } else {
            let alloc = build_alloca(ret_info);
            locals.insert(ret_place, alloc);
        }

        for (param, (local, &info)) in func_sig.params.iter().zip(locals_iter.by_ref()) {
            match param.mode {
                PassMode::Ignore => continue,
                PassMode::Direct(_) => {
                    let alloc = build_alloca(info);
                    bldr.write(info.ty, alloc, next_arg());
                    locals.insert(local, alloc);
                }
                PassMode::Cast(_, _) => {
                    todo!("Un-cast")
                }
                PassMode::Pointer(_) | PassMode::Stack(_) => {
                    let arg = next_arg().into_pointer_value();
                    locals.insert(local, arg);
                }
            }
        }

        for (local, &info) in locals_iter {
            locals.insert(local, build_alloca(info));
        }

        block
    }

    fn emit_epilogue() -> BasicBlock<'ctx> {
        todo!()
    }

    pub fn emit_func_body(&self) {
        self.emit_blocks();

        assert!(self.llvm_func.verify(true));
    }

    fn ty_ctx(&self) -> &'ext TyContext {
        self.bldr.ty_ctx
    }

    pub fn add_block(&self) -> BasicBlock<'ctx> {
        self.bldr.add_block(self.llvm_func)
    }
}
