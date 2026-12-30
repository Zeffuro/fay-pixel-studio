use crate::animation::Upload;
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Fingerprint([u8; 32]);

impl Fingerprint {
    pub fn of(clip: &Upload) -> Self {
        Self(
            Sha256::new()
                .chain_update([clip.kind as u8])
                .chain_update(&clip.data)
                .finalize()
                .into(),
        )
    }
}

#[derive(Debug, PartialEq)]
pub struct Allocation {
    pub order: Vec<u8>,
    pub changes: Vec<usize>,
}

pub struct Memory {
    file: File,
    known: [Option<Fingerprint>; 10],
    capacity: u8,
    interrupted: bool,
}

impl Memory {
    pub fn open(dir: &Path, address: &str, capacity: u8) -> Result<Self> {
        ensure!(
            (1..=10).contains(&capacity) && !address.trim().is_empty(),
            "Invalid panel memory"
        );
        std::fs::create_dir_all(dir)?;
        let id = Sha256::digest(address.trim().to_ascii_uppercase());
        let path = dir.join(format!("{id:x}.slots"));
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)?;
        file.try_lock().context("Panel memory is already in use")?;
        let mut known = [None; 10];
        let mut bytes = [0; 32];
        for entry in &mut known {
            match file.read_exact(&mut bytes) {
                Ok(()) if bytes != [0; 32] => *entry = Some(Fingerprint(bytes)),
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e.into()),
            }
        }
        let mut marker = [0];
        file.seek(SeekFrom::Start(320))?;
        let interrupted = file.read(&mut marker)? == 1 && marker[0] != 0;
        Ok(Self {
            interrupted,
            file,
            known,
            capacity,
        })
    }

    pub fn interrupted(&self) -> bool {
        self.interrupted
    }

    // The marker follows the ten fingerprints, so earlier indexes need no migration.
    pub(crate) fn writing(&mut self, slot: u8, payload: Option<Fingerprint>) -> Result<()> {
        self.record(slot, payload)?;
        self.interrupted = payload.is_none();
        self.file.seek(SeekFrom::Start(320))?;
        self.file.write_all(&[u8::from(self.interrupted)])?;
        self.file.sync_all()?;
        Ok(())
    }

    pub fn is_new(&self) -> Result<bool> {
        Ok(self.file.metadata()?.len() == 0)
    }

    pub fn seed_once(&mut self, keys: &[Fingerprint]) -> Result<()> {
        if self.is_new()? {
            ensure!(keys.len() <= 10, "Invalid stored list");
            for (index, key) in keys.iter().enumerate() {
                self.record(index as u8 + 1, Some(*key))?;
            }
        }
        Ok(())
    }

    pub fn forget_after(&mut self, keep: u8) -> Result<()> {
        ensure!(keep <= 10, "Invalid panel slot");
        for slot in (keep + 1)..=10 {
            self.record(slot, None)?;
        }
        Ok(())
    }

    pub(crate) fn record(&mut self, slot: u8, key: Option<Fingerprint>) -> Result<()> {
        ensure!((1..=10).contains(&slot), "Invalid panel slot");
        let index = usize::from(slot - 1);
        self.file.seek(SeekFrom::Start(index as u64 * 32))?;
        self.file.write_all(&key.map_or([0; 32], |f| f.0))?;
        self.file.sync_all()?;
        self.known[index] = key;
        Ok(())
    }

    pub(crate) fn lookup(&self, key: Fingerprint) -> Option<u8> {
        self.known[..usize::from(self.capacity)]
            .iter()
            .position(|saved| *saved == Some(key))
            .map(|index| index as u8 + 1)
    }

    pub fn allocate(&self, keys: &[Fingerprint]) -> Option<Allocation> {
        let (clips, _) = self.allocate_loop(keys, &[], false);
        (!keys.is_empty() && !clips.order.contains(&0)).then_some(clips)
    }

    pub fn allocate_loop(
        &self,
        keys: &[Fingerprint],
        events: &[Fingerprint],
        keep_unmatched: bool,
    ) -> (Allocation, Vec<(u8, bool)>) {
        let pool = &self.known[..usize::from(self.capacity)];
        let mut reserved = Vec::new();
        let mut occupied = [false; 11];
        let mut empty = pool.iter().filter(|slot| slot.is_none()).count();
        for (i, &key) in events.iter().take(pool.len() - 1).enumerate() {
            if events[..i].contains(&key) || keys.iter().all(|k| events[..=i].contains(k)) {
                break;
            }
            let hit = (1..=self.capacity)
                .rev()
                .find(|&s| !occupied[s as usize] && pool[s as usize - 1] == Some(key));
            if let Some(slot) = hit {
                occupied[slot as usize] = true;
            } else if keep_unmatched {
                if empty == 0 {
                    break;
                }
                empty -= 1;
            }
            reserved.push((hit.unwrap_or(0), hit.is_none()));
        }

        // A temporary cue can recall an identical event through the timed clip cache.
        let event_keys = &events[..reserved.len()];
        let mut order = Vec::with_capacity(keys.len());
        let mut hits = [false; 11];
        for &key in keys {
            if event_keys.contains(&key) {
                order.push(0);
                continue;
            }
            let slot = (1..=self.capacity)
                .find(|&s| !occupied[s as usize] && pool[s as usize - 1] == Some(key))
                .unwrap_or(0);
            hits[slot as usize] = true;
            order.push(slot);
        }
        for (slot, write) in &mut reserved {
            if !*write {
                continue;
            }
            let candidate = (1..=self.capacity)
                .rev()
                .filter(|&s| {
                    !occupied[s as usize] && (!keep_unmatched || pool[s as usize - 1].is_none())
                })
                .min_by_key(|&s| (hits[s as usize], pool[s as usize - 1].is_some()));
            let chosen = candidate.expect("Event capacity was reserved");
            *slot = chosen;
            occupied[chosen as usize] = true;
            if hits[chosen as usize] {
                for entry in &mut order {
                    if *entry == chosen {
                        *entry = 0;
                    }
                }
            }
        }
        let mut changes = vec![];
        for (index, key) in keys.iter().enumerate() {
            if order[index] != 0 || event_keys.contains(key) {
                continue;
            }
            let candidate = (1..=self.capacity)
                .filter(|&s| !occupied[s as usize] && !hits[s as usize])
                .filter(|&s| !keep_unmatched || pool[s as usize - 1].is_none())
                .min_by_key(|&s| (pool[s as usize - 1].is_some(), s as usize != index + 1));
            let Some(slot) = candidate else { break };
            occupied[slot as usize] = true;
            changes.push(index);
            for (entry, other) in order.iter_mut().zip(keys) {
                if key == other {
                    *entry = slot;
                }
            }
        }
        (Allocation { order, changes }, reserved)
    }

    pub fn reserve_event(&self, occupied: &[u8], key: Fingerprint) -> Option<(u8, bool)> {
        (1..=self.capacity)
            .rev()
            .filter(|slot| !occupied.contains(slot))
            .map(|slot| (slot, self.known[slot as usize - 1]))
            .min_by_key(|(_, known)| (known != &Some(key), known.is_some()))
            .map(|(slot, known)| (slot, known != Some(key)))
    }

    pub(crate) fn capacity(&self) -> u8 {
        self.capacity
    }

    pub(crate) fn preload_plan(&self, keys: &[Fingerprint], reserved: &[u8]) -> Vec<(usize, u8)> {
        let mut occupied = reserved.to_vec();
        occupied.extend(keys.iter().filter_map(|&key| self.lookup(key)));
        let mut writes = Vec::new();
        for (index, &key) in keys.iter().enumerate() {
            if self.lookup(key).is_some() || keys[..index].contains(&key) {
                continue;
            }
            let Some((slot, _)) = self.reserve_event(&occupied, key) else {
                break;
            };
            // Temporary connections have no playlist plan to identify occupied slots.
            if reserved.is_empty() && self.known[slot as usize - 1].is_some() {
                break;
            }
            occupied.push(slot);
            writes.push((index, slot));
        }
        writes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::act1025::Kind;
    fn key(n: u8) -> Fingerprint {
        Fingerprint([n; 32])
    }

    #[test]
    fn preload_keeps_playlist_alerts_and_later_hits_inside_managed_capacity() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("studio-preload-{}", std::process::id()));
        let mut memory = Memory::open(&dir, "test", 5)?;
        for slot in 1..=6 {
            memory.record(slot, Some(key(slot)))?;
        }
        let keys = [key(8), key(8), key(5), key(9), key(6)];
        assert!(memory.preload_plan(&keys, &[]).is_empty());
        memory.record(3, None)?;
        assert_eq!(memory.preload_plan(&keys, &[]), [(0, 3)]);
        assert_eq!(memory.preload_plan(&keys, &[1, 4]), [(0, 3), (3, 2)]);
        memory.record(3, Some(key(8)))?;
        memory.record(2, Some(key(9)))?;
        assert!(memory.preload_plan(&keys, &[1, 4]).is_empty());
        drop(memory);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn cache_tracks_payload_and_kind() {
        let hash = |kind, data| {
            Fingerprint::of(&Upload {
                kind,
                data: vec![data],
            })
        };
        assert_ne!(hash(Kind::Gif, 1), hash(Kind::Gif, 2));
        assert_ne!(hash(Kind::Gif, 1), hash(Kind::Png, 1));
    }

    #[test]
    fn overflow_protects_late_hits_goal_and_duplicate_assignments() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("studio-overflow-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let mut panel = Memory::open(&dir, "fixture", 10)?;
        for n in [1, 2, 3, 4, 5, 6, 8, 10] {
            panel.record(n, Some(key(n)))?;
        }
        let keys = [11, 12, 13, 14, 11, 1, 2, 3, 4, 5, 6, 8, 13, 8].map(key);
        let (clips, events) = panel.allocate_loop(&keys, &[key(10)], false);
        assert_eq!(events, [(10, false)]);
        assert_eq!(clips.order, [7, 9, 0, 0, 7, 1, 2, 3, 4, 5, 6, 8, 0, 8]);
        assert_eq!(clips.changes, [0, 1]);
        let (clips, events) = panel.allocate_loop(&[key(10), key(1)], &[key(10)], false);
        assert_eq!(events, [(10, false)]);
        assert_eq!(clips.order, [0, 1]);
        assert!(clips.changes.is_empty());
        let (clips, events) = panel.allocate_loop(&[key(10)], &[key(10)], false);
        assert!(events.is_empty());
        assert_eq!(clips.order, [10]);
        assert!(clips.changes.is_empty());
        let (clips, events) = panel.allocate_loop(&keys, &[key(15), key(10)], false);
        assert_eq!(events, [(9, true), (10, false)]);
        assert_eq!(clips.order, [7, 0, 0, 0, 7, 1, 2, 3, 4, 5, 6, 8, 0, 8]);
        assert_eq!(clips.changes, [0]);
        let repeated = vec![key(8); 5000];
        let cached = panel.allocate(&repeated).unwrap();
        assert!(cached.changes.is_empty());
        assert_eq!(cached.order, [8; 5000]);
        panel.record(7, Some(key(7)))?;
        panel.record(9, Some(key(9)))?;
        let (clips, events) = panel.allocate_loop(&keys, &[key(15), key(10)], true);
        assert!(events.is_empty());
        assert!(clips.changes.is_empty());
        assert_eq!(clips.order, [0, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 8, 0, 8]);
        let full = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 10].map(key);
        let (clips, events) = panel.allocate_loop(&full, &[key(15)], false);
        assert_eq!(events, [(10, true)]);
        assert!(clips.changes.is_empty());
        assert_eq!(clips.order, [1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 0]);
        drop(panel);
        for item in std::fs::read_dir(&dir)? {
            std::fs::remove_file(item?.path())?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[test]
    fn reuse_survives_reordering_duplicates_reconnect_and_partial_failure() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("studio-memory-{}", std::process::id()));
        std::fs::create_dir(&dir)?;
        let original = [key(1), key(2), key(3)];
        let mut panel = Memory::open(&dir, "ABC", 3)?;
        panel.seed_once(&original)?;
        assert_eq!(panel.reserve_event(&[2, 3], key(1)), Some((1, false)));
        assert_eq!(panel.reserve_event(&[1, 2, 3], key(4)), None);
        assert_eq!(panel.reserve_event(&[1, 2], key(4)), Some((3, true)));
        assert!(Memory::open(&dir, "abc", 3).is_err());
        assert_eq!(
            panel.allocate(&[key(3), key(2), key(3)]),
            Some(Allocation {
                order: vec![3, 2, 3],
                changes: vec![]
            })
        );
        assert_eq!(
            panel.allocate(&[key(4), key(1), key(3), key(4)]),
            Some(Allocation {
                order: vec![2, 1, 3, 2],
                changes: vec![0]
            })
        );
        assert!(panel.allocate(&[key(1), key(2), key(3), key(4)]).is_none());
        panel.record(2, None)?;
        drop(panel);
        let mut panel = Memory::open(&dir, " abc ", 4)?;
        panel.seed_once(&original)?;
        assert_eq!(panel.allocate(&original).unwrap().changes, [1]);
        panel.record(2, Some(key(2)))?;
        assert_eq!(panel.allocate(&[key(4), key(3)]).unwrap().order, [4, 3]);
        panel.forget_after(0)?;
        assert_eq!(panel.allocate(&original).unwrap().changes, [0, 1, 2]);
        drop(panel);
        for item in std::fs::read_dir(&dir)? {
            std::fs::remove_file(item?.path())?;
        }
        std::fs::remove_dir(dir)?;
        Ok(())
    }
}
