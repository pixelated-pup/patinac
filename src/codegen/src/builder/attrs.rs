use inkwell::{
    attributes::{Attribute, AttributeLoc},
    values::{CallSiteValue, FunctionValue},
};

use crate::builder::Builder;

pub trait AttrTarget {
    fn add_attr(&self, loc: AttributeLoc, attr: Attribute);
}

impl<'ctx> AttrTarget for FunctionValue<'ctx> {
    fn add_attr(&self, loc: AttributeLoc, attr: Attribute) {
        self.add_attribute(loc, attr);
    }
}

impl<'ctx> AttrTarget for CallSiteValue<'ctx> {
    fn add_attr(&self, loc: AttributeLoc, attr: Attribute) {
        self.add_attribute(loc, attr);
    }
}

macro_rules! simple_attrs {
    ($($name:ident)+) => {
        $(
            pub fn $name(&self) -> Attribute {
                self.ctx
                    .create_enum_attribute(attr_id(stringify!($name)), 0)
            }
        )+
    };
}

#[derive(Copy, Clone)]
#[repr(u8)]
pub enum AllocKind {
    Alloc = 1 << 0,
    Realloc = 1 << 1,
    Free = 1 << 2,
    Uninitialized = 1 << 3,
    Zeroed = 1 << 4,
    Aligned = 1 << 5,
}

impl<'ctx> Builder<'_, '_, 'ctx> {
    simple_attrs! {
        nofree
        noalias
        noundef
        nonnull
        readonly
        writeable
        zeroext
        dead_on_return
        noreturn
        nounwind
    }

    pub fn sret(&self, size: u32) -> Attribute {
        // TODO: Use b8 instead of i8?
        self.ctx
            .create_type_attribute(attr_id("sret"), self.ty_i8().array_type(size).into())
    }

    pub fn byval(&self, size: u32) -> Attribute {
        // TODO: Use b8 instead of i8?
        self.ctx
            .create_type_attribute(attr_id("byval"), self.ty_i8().array_type(size).into())
    }

    pub fn align(&self, align: u32) -> Attribute {
        self.ctx
            .create_enum_attribute(attr_id("align"), align.into())
    }

    pub fn allockind(&self, kinds: &[AllocKind]) -> Attribute {
        let val = kinds.iter().fold(0, |acc, kind| acc | *kind as u64);
        self.ctx.create_enum_attribute(attr_id("allockind"), val)
    }
}

fn attr_id(name: &str) -> u32 {
    let id = Attribute::get_named_enum_kind_id(name);
    assert_ne!(id, 0);
    id
}
