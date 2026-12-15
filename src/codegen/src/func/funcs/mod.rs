pub mod runtime;
pub mod witnesses;

use std::{array, fmt::Debug};

use inkwell::{
    basic_block::BasicBlock,
    module::Linkage,
    values::{BasicValueEnum, FunctionValue},
};

use crate::{CodegenState, abi::FuncSig, builder::Builder};

fn func<'ext, 'ctx, 'sig, const BLOCKS: usize, const ARGS: usize, ARG>(
    state: &CodegenState<'ext, 'ctx>,
    bldr: &Builder<'ext, 'ctx>,
    name: &str,
    sig: impl FnOnce() -> FuncSig, // Thunked so that we don't compute it if the function is cached.
    body: impl FnOnce(FunctionValue<'ctx>, [ARG; ARGS], [BasicBlock<'ctx>; BLOCKS]),
) -> FunctionValue<'ctx>
where
    ARG: TryFrom<BasicValueEnum<'ctx>, Error: Debug>,
{
    if let Some(func) = state.module.get_function(name) {
        return func;
    }

    // Save the builder's current insertion block to restore at the end.
    let prev_block = bldr.curr_block();

    let func = state.add_func(name, &sig(), Linkage::Internal);
    let args = array::from_fn(|i| {
        func.get_nth_param(i.try_into().unwrap())
            .unwrap()
            .try_into()
            .unwrap()
    });
    let blocks = array::from_fn(|_| bldr.add_block(func));
    body(func, args, blocks);

    bldr.position_after(prev_block);

    func
}
