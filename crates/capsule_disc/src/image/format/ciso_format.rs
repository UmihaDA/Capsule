use super::block_format::{Block, BlockFormat};
use super::storage::{Storage, check_length, read_at};
use crate::bytes::ByteView;
use crate::image::DiscImageError;

/// The first bytes of the file.
pub(super) const MARKER: [u8; 4] = *b"CISO";
const HEADER_SIZE: u64 = 0x8000;
const BLOCK_SIZE_FIELD: usize = 4;
/// Position of the bytes that tell which blocks are stored.
const MAP_OFFSET: usize = 8;
const STORED: u8 = 1;
/// Logical size of a standard GameCube disc, before block alignment.
const GAMECUBE_DISC_BYTES: u64 = 1_459_978_240;

/// An image without its empty blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CisoFormat {
    block_size: u64,
    /// Position of each block in the file, or nothing when it is empty.
    blocks: Vec<Option<u64>>,
}

impl CisoFormat {
    /// Reads where the blocks are.
    pub(super) fn open(storage: &mut dyn Storage) -> Result<Self, DiscImageError> {
        let header = read_at(storage, 0, HEADER_SIZE)?;
        let header = ByteView::new(&header);
        let block_size = u64::from(header.u32_little_endian(BLOCK_SIZE_FIELD)?);
        if block_size == 0 {
            return Err(DiscImageError::DamagedBlock { block: 0 });
        }
        let map = header.slice(MAP_OFFSET, header.len() - MAP_OFFSET)?;
        let mut next = HEADER_SIZE;
        let blocks = map
            .iter()
            .map(|&state| {
                (state == STORED).then(|| {
                    let place = next;
                    next += block_size;
                    place
                })
            })
            .collect();
        check_length(storage, next)?;
        Ok(Self { block_size, blocks })
    }
}

impl BlockFormat for CisoFormat {
    fn size(&self) -> Option<u64> {
        // CISO omits the original length. Only infer it when the last stored block agrees.
        let last = self.block(GAMECUBE_DISC_BYTES - 1)?;
        let stored = self.blocks.iter().rposition(Option::is_some)?;
        (self.block_size <= GAMECUBE_DISC_BYTES && stored == last.index).then_some(GAMECUBE_DISC_BYTES)
    }

    fn block(&self, offset: u64) -> Option<Block> {
        let block = Block::regular(offset, self.block_size)?;
        (block.index < self.blocks.len()).then_some(block)
    }

    fn read(&self, storage: &mut dyn Storage, block: Block) -> Result<Vec<u8>, DiscImageError> {
        match self.blocks.get(block.index).copied().flatten() {
            Some(place) => read_at(storage, place, self.block_size),
            None => Ok(vec![0; self.block_size as usize]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_map_ending_in_the_last_gamecube_block_has_a_known_length() {
        let block_size = 2 * 1024 * 1024;
        let blocks = GAMECUBE_DISC_BYTES.div_ceil(block_size) as usize;
        let mut format = CisoFormat {
            block_size,
            blocks: vec![None; blocks + 1],
        };
        format.blocks[0] = Some(HEADER_SIZE);
        assert_eq!(format.size(), None);
        format.blocks[blocks - 1] = Some(HEADER_SIZE + block_size);
        assert_eq!(format.size(), Some(GAMECUBE_DISC_BYTES));
        format.blocks[blocks] = Some(HEADER_SIZE + block_size * 2);
        assert_eq!(format.size(), None);
    }
}
