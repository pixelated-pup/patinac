mod runtime;
mod witnesses;

use std::{array, fmt::Debug};

use inkwell::{
    basic_block::BasicBlock,
    module::Linkage,
    values::{BasicValueEnum, FunctionValue},
};

use crate::{abi::FuncSig, builder::Builder};

impl<'ctx> Builder<'_, '_, 'ctx> {
    fn func<const BLOCKS: usize, const ARGS: usize, ARG>(
        &self,
        name: &str,
        sig: impl FnOnce() -> FuncSig, // Thunked so that we don't compute it if the function is cached.
        body: impl FnOnce(FunctionValue<'ctx>, [ARG; ARGS], [BasicBlock<'ctx>; BLOCKS]),
    ) -> FunctionValue<'ctx>
    where
        ARG: TryFrom<BasicValueEnum<'ctx>, Error: Debug>,
    {
        if let Some(func) = self.module.get_function(name) {
            return func;
        }

        // Save the builder's current insertion block to restore at the end.
        let prev_block = self.curr_block();

        let func = self.add_func(name, &sig(), Linkage::Internal);
        let args = array::from_fn(|i| {
            func.get_nth_param(i.try_into().unwrap())
                .unwrap()
                .try_into()
                .unwrap()
        });
        let blocks = array::from_fn(|_| self.add_block(func));
        body(func, args, blocks);

        self.position_after(prev_block);

        func
    }
}
