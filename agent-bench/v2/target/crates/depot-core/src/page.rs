/// Offset pagination request. `page` is 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRequest {
    pub page: usize,
    pub per_page: usize,
}

impl PageRequest {
    pub const MAX_PER_PAGE: usize = 200;
    pub fn new(page: usize, per_page: usize) -> Self {
        PageRequest { page: page.max(1), per_page: per_page.clamp(1, Self::MAX_PER_PAGE) }
    }
    pub fn offset(&self) -> usize {
        (self.page - 1) * self.per_page
    }
}

impl Default for PageRequest {
    fn default() -> Self {
        PageRequest::new(1, 50)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub page: usize,
    pub per_page: usize,
    pub total: usize,
}

impl<T> Page<T> {
    pub fn from_vec(all: Vec<T>, req: PageRequest) -> Page<T> {
        let total = all.len();
        let items = all.into_iter().skip(req.offset()).take(req.per_page).collect();
        Page { items, page: req.page, per_page: req.per_page, total }
    }
    pub fn total_pages(&self) -> usize {
        self.total.div_ceil(self.per_page)
    }
}
