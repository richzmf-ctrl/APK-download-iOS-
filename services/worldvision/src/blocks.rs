//! Block name → map colour. Names that match nothing get a marked fallback colour.
use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, RwLock};

pub type Rgb = [u8; 3];
/// Bright magenta: visibly "unsupported block", never used by a known block.
pub const FALLBACK: Rgb = [214, 60, 214];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Air,
    /// Too thin to colour a whole block (flowers, torches, rails).
    Thin,
    Water,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    None,
    Grass,
    Foliage,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: Kind,
    pub rgb: Rgb,
    pub tint: Tint,
}

#[derive(Default)]
pub struct Registry {
    map: RwLock<HashMap<String, Arc<Block>>>,
    unknown: Mutex<BTreeSet<String>>,
}

impl Registry {
    pub fn get(&self, name: &str) -> Arc<Block> {
        if let Some(b) = self.map.read().unwrap().get(name) {
            return b.clone();
        }
        let b = Arc::new(resolve(name).unwrap_or_else(|| {
            self.unknown.lock().unwrap().insert(name.to_string());
            Block { kind: Kind::Solid, rgb: FALLBACK, tint: Tint::None }
        }));
        self.map.write().unwrap().insert(name.into(), b.clone());
        b
    }
    /// Blocks seen in the world that are drawn with the fallback colour.
    pub fn unknown(&self) -> Vec<String> {
        self.unknown.lock().unwrap().iter().cloned().collect()
    }
}

fn hex(v: u32) -> Rgb {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8]
}

const DYES: [(&str, u32, u32); 16] = [
    // name, wool/concrete colour, terracotta colour
    ("white", 0xe4e9ea, 0xd1b1a1), ("orange", 0xe06100, 0xa15325), ("magenta", 0xa9309f, 0x95576c),
    ("light_blue", 0x2389c6, 0x706c8a), ("yellow", 0xf0af15, 0xba8523), ("lime", 0x5ea818, 0x677534),
    ("pink", 0xd5658e, 0xa04d4e), ("gray", 0x36393d, 0x392a23), ("light_gray", 0x7d7d73, 0x876a61),
    ("cyan", 0x157788, 0x565a5b), ("purple", 0x641f9c, 0x764556), ("blue", 0x2c2e8f, 0x4a3b5b),
    ("brown", 0x603b1f, 0x4d3323), ("green", 0x495b24, 0x4c532a), ("red", 0x8e2020, 0x8f3d2e), ("black", 0x101115, 0x251610),
];

const WOODS: [(&str, u32, u32, u32); 13] = [
    // name, planks, bark, leaves
    ("dark_oak", 0x432b14, 0x3c2e1a, 0x59832b), ("pale_oak", 0xe3d9d8, 0x584d4b, 0x747a72), ("oak", 0xa2834f, 0x6d5533, 0x59832b),
    ("spruce", 0x735531, 0x3b2611, 0x476e47), ("birch", 0xc0af79, 0xd9d7d2, 0x6b8f45), ("jungle", 0xa07351, 0x554419, 0x59832b),
    ("acacia", 0xa85a32, 0x676157, 0x59832b), ("mangrove", 0x763631, 0x544329, 0x5c8a2b), ("cherry", 0xe3b3ad, 0x372129, 0xe5acc2),
    ("bamboo", 0xc1ad50, 0x7f8f39, 0x59832b), ("crimson", 0x653147, 0x5d1a1e, 0x730808), ("warped", 0x2b6963, 0x3a3b4e, 0x177879),
    ("poplar", 0xc9b77a, 0x8f8a7c, 0x8fa348),
];

/// Matched against the name after shape suffixes (stairs, slab, wall…) are removed.
const EXACT: &[(&str, u32)] = &[
    ("stone", 0x7e7e7e), ("smooth_stone", 0x9e9e9e), ("cobblestone", 0x7a7a7a), ("mossy_cobblestone", 0x6e775e), ("stone_brick", 0x7a7a7a),
    ("mossy_stone_brick", 0x737969), ("cracked_stone_brick", 0x767676), ("chiseled_stone_brick", 0x777777), ("infested_stone", 0x7e7e7e),
    ("granite", 0x956756), ("polished_granite", 0x9a6b59), ("diorite", 0xbcbcbc), ("polished_diorite", 0xc0c1c2), ("andesite", 0x888888), ("polished_andesite", 0x848784),
    ("deepslate", 0x505052), ("cobbled_deepslate", 0x4d4d50), ("polished_deepslate", 0x484849), ("deepslate_brick", 0x464647), ("deepslate_tile", 0x363637), ("chiseled_deepslate", 0x363636), ("reinforced_deepslate", 0x50534f), ("infested_deepslate", 0x505052),
    ("tuff", 0x6c6d66), ("polished_tuff", 0x616863), ("tuff_brick", 0x62675f), ("chiseled_tuff", 0x595e57), ("calcite", 0xdfe0dc), ("dripstone_block", 0x866b5c), ("pointed_dripstone", 0x866b5c),
    ("dirt", 0x866043), ("coarse_dirt", 0x77553b), ("rooted_dirt", 0x90674c), ("farmland", 0x8f6646), ("mud", 0x3c393c), ("packed_mud", 0x8e6a4f), ("mud_brick", 0x89674f), ("muddy_mangrove_roots", 0x463a2d), ("mangrove_roots", 0x4b3b26),
    ("dirt_path", 0x947a41), ("grass_path", 0x947a41), ("podzol", 0x5b3f18), ("mycelium", 0x6f6265), ("clay", 0xa0a6b3), ("gravel", 0x837f7e), ("suspicious_gravel", 0x837f7e),
    ("sand", 0xdbcfa3), ("suspicious_sand", 0xdbcfa3), ("red_sand", 0xbe6621), ("sandstone", 0xd8cb9b), ("smooth_sandstone", 0xdfd6aa), ("cut_sandstone", 0xd9ce9f), ("chiseled_sandstone", 0xd8ca9b),
    ("red_sandstone", 0xb5611f), ("smooth_red_sandstone", 0xb5621f), ("cut_red_sandstone", 0xbd651f), ("chiseled_red_sandstone", 0xb7601b),
    ("snow", 0xf9fefe), ("snow_block", 0xf9fefe), ("powder_snow", 0xf8fdfd), ("ice", 0x91b7fd), ("frosted_ice", 0x8cb5fd), ("packed_ice", 0x8db4fa), ("blue_ice", 0x74a7fd),
    ("bedrock", 0x555555), ("obsidian", 0x0f0a18), ("crying_obsidian", 0x200a3c), ("lava", 0xd45a12), ("magma_block", 0x8e3f1f), ("fire", 0xd48c36), ("soul_fire", 0x33c1c5),
    ("netherrack", 0x612626), ("nether_brick", 0x2c151a), ("red_nether_brick", 0x450709), ("cracked_nether_brick", 0x281417), ("chiseled_nether_brick", 0x2f171c), ("nether_wart_block", 0x720202), ("warped_wart_block", 0x167779), ("crimson_nylium", 0x821f1f), ("warped_nylium", 0x2b7265),
    ("soul_sand", 0x513e32), ("soul_soil", 0x4b392e), ("basalt", 0x505156), ("smooth_basalt", 0x48484e), ("polished_basalt", 0x636365), ("blackstone", 0x2a2329), ("gilded_blackstone", 0x372a26), ("polished_blackstone", 0x353038), ("polished_blackstone_brick", 0x302b32), ("chiseled_polished_blackstone", 0x353038), ("cracked_polished_blackstone_brick", 0x2c252b),
    ("glowstone", 0xab8354), ("shroomlight", 0xf09246), ("quartz", 0xebe5de), ("quartz_block", 0xebe5de), ("smooth_quartz", 0xebe5de), ("quartz_brick", 0xeae5dd), ("quartz_pillar", 0xebe6e0), ("chiseled_quartz_block", 0xe7e2da), ("ancient_debris", 0x5e4239),
    ("end_stone", 0xdbde9e), ("end_stone_brick", 0xdae0a2), ("purpur", 0xa97da9), ("purpur_block", 0xa97da9), ("purpur_pillar", 0xab81ab), ("chorus_plant", 0x5d395d), ("chorus_flower", 0x977897), ("dragon_egg", 0x0c090f), ("end_portal_frame", 0x5b7861), ("end_portal", 0x0b0f1a), ("end_gateway", 0x0b0f1a), ("nether_portal", 0x5a0dc2),
    ("water_cauldron", 0x494849), ("cauldron", 0x494849), ("lava_cauldron", 0xa0562a), ("powder_snow_cauldron", 0xa0a5a6),
    ("cactus", 0x557f2b), ("pumpkin", 0xc67618), ("carved_pumpkin", 0xc67618), ("jack_o_lantern", 0xd79835), ("melon", 0x6f911e), ("hay_block", 0xa68b0c), ("dried_kelp_block", 0x323a26), ("bee_nest", 0xcaa04b), ("beehive", 0xb4925a), ("honey_block", 0xfbb934), ("honeycomb_block", 0xe5941d), ("slime_block", 0x6fc05b),
    ("brown_mushroom_block", 0x957051), ("red_mushroom_block", 0xc82e2d), ("mushroom_stem", 0xcbc4b9), ("moss_block", 0x596d2d), ("pale_moss_block", 0x6b7069), ("moss", 0x596d2d), ("pale_moss", 0x6b7069), ("sculk", 0x0c1d24), ("sculk_catalyst", 0x0f2026), ("sculk_shrieker", 0xc6cd8c), ("sculk_sensor", 0x074654), ("calibrated_sculk_sensor", 0x1b4f61),
    ("azalea", 0x657c2f), ("flowering_azalea", 0x70793f), ("azalea_leaves", 0x5a722c), ("flowering_azalea_leaves", 0x636f3d), ("big_dripleaf", 0x6f8e33), ("resin", 0xd95f14), ("creaking_heart", 0x5c4a45),
    ("crafting_table", 0x7a4a2b), ("furnace", 0x6e6e6e), ("blast_furnace", 0x505051), ("smoker", 0x555350), ("bookshelf", 0x755e3b), ("chiseled_bookshelf", 0xb18e56), ("chest", 0xa2742a), ("trapped_chest", 0xa2742a), ("ender_chest", 0x2a3a3c), ("barrel", 0x87653a), ("hopper", 0x4b4a4b), ("dispenser", 0x7a7a7a), ("dropper", 0x7a7a7a), ("crafter", 0x706262), ("observer", 0x626262), ("piston", 0x99815a), ("sticky_piston", 0x72905a), ("piston_head", 0x99815a), ("moving_piston", 0x99815a), ("note_block", 0x593b2a), ("jukebox", 0x5e402f), ("loom", 0x8e775b), ("composter", 0x704629), ("lectern", 0xad8952), ("cartography_table", 0x67574a), ("fletching_table", 0xc5b485), ("smithing_table", 0x393b46), ("grindstone", 0x8c8c8c), ("stonecutter", 0x7b766f), ("enchanting_table", 0x814b55), ("anvil", 0x444444), ("chipped_anvil", 0x444444), ("damaged_anvil", 0x444444), ("bell", 0xfde959), ("brewing_stand", 0x7a6551), ("beacon", 0x76ddd7), ("conduit", 0xa08c71), ("lodestone", 0x93959a), ("respawn_anchor", 0x4b1a8f), ("spawner", 0x242f3f), ("mob_spawner", 0x242f3f), ("trial_spawner", 0x303d48), ("vault", 0x3a4c52), ("command_block", 0xb18467), ("chain_command_block", 0x84a094), ("repeating_command_block", 0x816fb0), ("structure_block", 0x594a5a), ("jigsaw", 0x504650), ("test_block", 0x9a9a9a), ("test_instance_block", 0x9a9a9a), ("tnt", 0xb1442f), ("target", 0xe2aa9e), ("campfire", 0x4f4b44), ("soul_campfire", 0x4f4b44), ("lightning_rod", 0xc56f53), ("decorated_pot", 0x7e4534), ("flower_pot", 0x7c4535), ("cake", 0xf8dfd6), ("cobweb", 0xe4e9ea), ("sponge", 0xc4c04b), ("wet_sponge", 0xabb546), ("sea_lantern", 0xacc8be), ("heavy_core", 0x525661), ("bone_block", 0xe5e1cf), ("scaffolding", 0xaa8449), ("daylight_detector", 0x82755e), ("redstone_lamp", 0x5f371f), ("dried_ghast", 0xb4a9a6),
    ("prismarine", 0x639c97), ("prismarine_brick", 0x63ab9e), ("dark_prismarine", 0x335b4b), ("brick", 0x976153), ("terracotta", 0x985e44), ("glass", 0xc0dbe0), ("tinted_glass", 0x2b272d), ("iron_bars", 0x888b87), ("iron_door", 0xc2c1c1), ("iron_trapdoor", 0xcacaca), ("chain", 0x333a4a), ("iron_chain", 0x333a4a),
    ("coal_block", 0x101010), ("iron_block", 0xdcdcdc), ("gold_block", 0xf6d03d), ("diamond_block", 0x62ede4), ("emerald_block", 0x2acb57), ("lapis_block", 0x1f438c), ("redstone_block", 0xb01805), ("netherite_block", 0x423d3f), ("raw_iron_block", 0xa6886b), ("raw_gold_block", 0xdda92e), ("raw_copper_block", 0x9a694f), ("amethyst_block", 0x8561bf), ("budding_amethyst", 0x8460ba), ("bamboo_block", 0x7f8f39), ("bamboo_mosaic", 0xbeaa4e), ("lily_pad", 0x208030), ("sea_pickle", 0x5a6127), ("turtle_egg", 0xe4e3bf), ("sniffer_egg", 0x89684c), ("frogspawn", 0x6a5b52),
    ("ochre_froglight", 0xfaf5ce), ("verdant_froglight", 0xe5f4e4), ("pearlescent_froglight", 0xf5f0ef), ("heavy_weighted_pressure_plate", 0xdcdcdc), ("light_weighted_pressure_plate", 0xf6d03d),
    ("cinnabar", 0x8e3b36), ("polished_cinnabar", 0x96403a), ("cinnabar_brick", 0x8a3934), ("sulfur", 0xd6c94d), ("polished_sulfur", 0xdacd57), ("sulfur_brick", 0xd0c24a), ("potent_sulfur", 0xc9bb3c),
];

const THIN: &[&str] = &[
    "torch", "wall_torch", "rail", "button", "lever", "tripwire", "redstone_wire", "repeater", "comparator", "ladder", "vine", "sapling", "flower",
    "sign", "banner", "tulip", "grass_plant", "short_grass", "tall_grass", "fern", "large_fern", "dead_bush", "dandelion", "poppy", "orchid", "allium",
    "azure_bluet", "daisy", "cornflower", "lily_of_the_valley", "wither_rose", "sunflower", "lilac", "rose_bush", "peony", "torchflower", "pitcher_plant", "pitcher_crop",
    "sugar_cane", "brown_mushroom", "red_mushroom", "wheat", "carrots", "potatoes", "beetroots", "nether_wart", "stem_crop", "pumpkin_stem", "melon_stem", "sweet_berry_bush",
    "end_rod", "crimson_roots", "warped_roots", "nether_sprouts", "crimson_fungus", "warped_fungus", "weeping_vines", "twisting_vines", "lichen", "roots", "small_dripleaf",
    "spore_blossom", "pink_petals", "wildflowers", "leaf_litter", "firefly_bush", "bush", "short_dry_grass", "tall_dry_grass", "cactus_flower", "cave_vines", "cave_vines_plant", "cocoa", "candle",
    "head", "skull", "lantern", "propagule", "eyeblossom", "resin_clump", "hanging_moss", "sculk_vein", "amethyst_cluster", "amethyst_bud", "potted", "copper_golem_statue", "shelf", "big_dripleaf_stem", "golden_dandelion", "attached",
];

const SHAPES: &[&str] = &["_stairs", "_slab", "_double_slab", "_wall", "_fence_gate", "_fence", "_pressure_plate", "_trapdoor", "_door", "_carpet", "_bed", "_pane", "_grate", "_bulb", "_bars", "_chain", "_chest"];

fn solid(rgb: u32) -> Option<Block> {
    Some(Block { kind: Kind::Solid, rgb: hex(rgb), tint: Tint::None })
}

pub fn resolve(full: &str) -> Option<Block> {
    let n = full.split_once(':').map_or(full, |x| x.1);
    let of = |kind, rgb, tint| Some(Block { kind, rgb: hex(rgb), tint });
    match n {
        "air" | "cave_air" | "void_air" | "barrier" | "structure_void" | "light" => return of(Kind::Air, 0, Tint::None),
        "water" | "flowing_water" | "bubble_column" | "kelp" | "kelp_plant" | "seagrass" | "tall_seagrass" => return of(Kind::Water, 0x3f76e4, Tint::None),
        // The plant was called "grass" until 1.20.2; the block was already "grass_block".
        "grass" | "sulfur_spike" => return of(Kind::Thin, 0x6a8a3a, Tint::None),
        "chiseled_tuff_bricks" => return solid(0x63685f),
        "cracked_deepslate_bricks" | "cracked_deepslate_tiles" => return solid(0x3f3f40),
        "flowing_lava" => return solid(0xd45a12),
        "grass_block" => return of(Kind::Solid, 0x939393, Tint::Grass),
        _ => {}
    }
    if let Some(e) = EXACT.iter().find(|e| e.0 == n) {
        return solid(e.1);
    }
    // Thin blocks before materials, so "oak_sign" is not drawn as a plank block.
    if THIN.iter().any(|t| n == *t || n.ends_with(&format!("_{t}")) || (*t == "potted" && n.starts_with("potted_"))) {
        return of(Kind::Thin, 0x6a8a3a, Tint::None);
    }
    if n.contains("coral") {
        let c = if n.contains("dead") { 0x857d79 } else if n.contains("tube") { 0x3157cf } else if n.contains("brain") { 0xcf5b9f } else if n.contains("bubble") { 0xa51aa2 } else if n.contains("fire") { 0xa3232e } else { 0xd8c742 };
        return if n.ends_with("_block") { solid(c) } else { of(Kind::Water, 0x3f76e4, Tint::None) };
    }
    if let Some(l) = n.strip_suffix("_leaves") {
        if let Some(w) = WOODS.iter().find(|w| w.0 == l) {
            let tinted = matches!(l, "oak" | "dark_oak" | "jungle" | "acacia" | "mangrove");
            return of(Kind::Solid, if tinted { 0x8f8f8f } else { w.3 }, if tinted { Tint::Foliage } else { Tint::None });
        }
        return of(Kind::Solid, 0x8f8f8f, Tint::Foliage);
    }
    if let Some(base) = n.strip_suffix("_ore") {
        return solid(if base.starts_with("deepslate") { 0x545457 } else if base.starts_with("nether") { 0x6b302a } else { 0x7f7c79 });
    }
    let mut b = n;
    for s in SHAPES {
        if let Some(x) = b.strip_suffix(s) {
            b = x;
            break;
        }
    }
    if let Some(c) = b.find("copper").map(|_| if b.contains("oxidized") { 0x52a284 } else if b.contains("weathered") { 0x6c996e } else if b.contains("exposed") { 0xa17d67 } else { 0xc06b4f }) {
        return solid(c);
    }
    for d in DYES.iter().filter(|d| b == d.0 || b.strip_prefix(d.0).is_some_and(|r| r.starts_with('_'))).max_by_key(|d| d.0.len()).into_iter() {
        let rest = b[d.0.len()..].trim_start_matches('_');
        if rest.is_empty() || ["wool", "concrete", "concrete_powder", "stained_glass", "shulker_box", "glazed_terracotta"].contains(&rest) {
            return solid(d.1);
        }
        if rest == "terracotta" {
            return solid(d.2);
        }
    }
    if b == "shulker_box" {
        return solid(0x8b618b);
    }
    let w = b.strip_prefix("stripped_").unwrap_or(b);
    for x in &WOODS {
        if let Some(r) = w.strip_prefix(x.0) {
            return match r.trim_start_matches('_') {
                "log" | "wood" | "stem" | "hyphae" if w == b => solid(x.2),
                "" | "planks" | "log" | "wood" | "stem" | "hyphae" | "mosaic" | "block" => solid(x.1),
                _ => continue,
            };
        }
    }
    let singular = b.strip_suffix('s').unwrap_or(b);
    EXACT.iter().find(|e| e.0 == b || e.0 == singular || e.0.strip_suffix("_block") == Some(b)).and_then(|e| solid(e.1))
}

/// Pre-1.13 numeric block ids.
pub fn legacy_name(id: u16, data: u8) -> String {
    let dye = |s: &str| format!("{}_{s}", DYES[(data & 15) as usize].0);
    let wood = |i: u8, s: &str| format!("{}_{s}", ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"][(i as usize).min(5)]);
    let slab = |d: u8| ["smooth_stone", "sandstone", "oak_planks", "cobblestone", "bricks", "stone_bricks", "nether_bricks", "quartz_block"][(d & 7) as usize].to_string();
    let s = match id {
        0 => "air", 1 => ["stone", "granite", "polished_granite", "diorite", "polished_diorite", "andesite", "polished_andesite"][(data as usize).min(6)],
        2 => "grass_block", 3 => ["dirt", "coarse_dirt", "podzol"][(data as usize).min(2)], 4 => "cobblestone", 5 => return wood(data, "planks"), 6 => "oak_sapling", 7 => "bedrock",
        8 | 9 => "water", 10 | 11 => "lava", 12 => if data == 1 { "red_sand" } else { "sand" }, 13 => "gravel", 14 => "gold_ore", 15 => "iron_ore", 16 => "coal_ore",
        17 => return wood(data & 3, "log"), 18 => return wood(data & 3, "leaves"), 19 => "sponge", 20 => "glass", 21 => "lapis_ore", 22 => "lapis_block", 23 => "dispenser", 24 => "sandstone", 25 => "note_block",
        26 => "red_bed", 27 | 28 | 66 | 157 => "rail", 29 => "sticky_piston", 30 => "cobweb", 31 => "short_grass", 32 => "dead_bush", 33 => "piston", 34 => "piston_head", 35 => return dye("wool"), 36 => "moving_piston",
        37 => "dandelion", 38 => "poppy", 39 => "brown_mushroom", 40 => "red_mushroom", 41 => "gold_block", 42 => "iron_block", 43 | 44 => return slab(data), 45 => "bricks", 46 => "tnt", 47 => "bookshelf", 48 => "mossy_cobblestone", 49 => "obsidian",
        50 => "torch", 51 => "fire", 52 => "spawner", 53 => "oak_stairs", 54 => "chest", 55 => "redstone_wire", 56 => "diamond_ore", 57 => "diamond_block", 58 => "crafting_table", 59 => "wheat", 60 => "farmland", 61 | 62 => "furnace", 63 | 68 => "oak_sign", 64 => "oak_door", 65 => "ladder", 67 => "cobblestone_stairs", 69 => "lever",
        70 => "stone_pressure_plate", 71 => "iron_door", 72 => "oak_pressure_plate", 73 | 74 => "redstone_ore", 75 | 76 => "redstone_torch", 77 | 143 => "stone_button", 78 => "snow", 79 => "ice", 80 => "snow_block", 81 => "cactus", 82 => "clay", 83 => "sugar_cane", 84 => "jukebox", 85 => "oak_fence", 86 => "pumpkin", 87 => "netherrack", 88 => "soul_sand", 89 => "glowstone",
        90 => "nether_portal", 91 => "jack_o_lantern", 92 => "cake", 93 | 94 => "repeater", 95 => return dye("stained_glass"), 96 => "oak_trapdoor", 97 => "infested_stone", 98 => "stone_bricks", 99 => "brown_mushroom_block", 100 => "red_mushroom_block", 101 => "iron_bars", 102 => "glass_pane", 103 => "melon", 104 => "pumpkin_stem", 105 => "melon_stem", 106 => "vine", 107 => "oak_fence_gate", 108 => "brick_stairs", 109 => "stone_brick_stairs",
        110 => "mycelium", 111 => "lily_pad", 112 => "nether_bricks", 113 => "nether_brick_fence", 114 => "nether_brick_stairs", 115 => "nether_wart", 116 => "enchanting_table", 117 => "brewing_stand", 118 => "cauldron", 119 => "end_portal", 120 => "end_portal_frame", 121 => "end_stone", 122 => "dragon_egg", 123 | 124 => "redstone_lamp", 125 | 126 => return wood(data & 7, "planks"), 127 => "cocoa", 128 => "sandstone_stairs", 129 => "emerald_ore",
        130 => "ender_chest", 131 => "tripwire", 132 => "tripwire", 133 => "emerald_block", 134 => "spruce_stairs", 135 => "birch_stairs", 136 => "jungle_stairs", 137 => "command_block", 138 => "beacon", 139 => "cobblestone_wall", 140 => "flower_pot", 141 => "carrots", 142 => "potatoes", 144 => "skeleton_skull", 145 => "anvil", 146 => "trapped_chest", 147 => "light_weighted_pressure_plate", 148 => "heavy_weighted_pressure_plate", 149 | 150 => "comparator",
        151 | 178 => "daylight_detector", 152 => "redstone_block", 153 => "nether_quartz_ore", 154 => "hopper", 155 => "quartz_block", 156 => "quartz_stairs", 158 => "dropper", 159 => return dye("terracotta"), 160 => return dye("stained_glass_pane"), 161 => return wood((data & 1) + 4, "leaves"), 162 => return wood((data & 1) + 4, "log"), 163 => "acacia_stairs", 164 => "dark_oak_stairs", 165 => "slime_block", 166 => "barrier", 167 => "iron_trapdoor", 168 => ["prismarine", "prismarine_bricks", "dark_prismarine"][(data as usize).min(2)], 169 => "sea_lantern",
        170 => "hay_block", 171 => return dye("carpet"), 172 => "terracotta", 173 => "coal_block", 174 => "packed_ice", 175 => "tall_grass", 176 | 177 => "white_banner", 179 => "red_sandstone", 180 => "red_sandstone_stairs", 181 | 182 => "red_sandstone_slab", 183 => "spruce_fence_gate", 184 => "birch_fence_gate", 185 => "jungle_fence_gate", 186 => "dark_oak_fence_gate", 187 => "acacia_fence_gate", 188 => "spruce_fence", 189 => "birch_fence", 190 => "jungle_fence", 191 => "dark_oak_fence", 192 => "acacia_fence", 193 => "spruce_door", 194 => "birch_door", 195 => "jungle_door", 196 => "acacia_door", 197 => "dark_oak_door",
        198 => "end_rod", 199 => "chorus_plant", 200 => "chorus_flower", 201 => "purpur_block", 202 => "purpur_pillar", 203 => "purpur_stairs", 204 | 205 => "purpur_slab", 206 => "end_stone_bricks", 207 => "beetroots", 208 => "dirt_path", 209 => "end_gateway", 210 => "repeating_command_block", 211 => "chain_command_block", 212 => "frosted_ice", 213 => "magma_block", 214 => "nether_wart_block", 215 => "red_nether_bricks", 216 => "bone_block", 217 => "structure_void", 218 => "observer",
        219..=234 => return format!("{}_shulker_box", DYES[(id - 219) as usize].0),
        235..=250 => return format!("{}_glazed_terracotta", DYES[(id - 235) as usize].0),
        251 => return dye("concrete"), 252 => return dye("concrete_powder"), 255 => "structure_block",
        _ => return format!("legacy:{id}"),
    };
    s.into()
}

/// (grass, foliage) colours for a biome name.
pub fn biome_tint(name: &str) -> (Rgb, Rgb) {
    let n = name.rsplit(':').next().unwrap_or(name);
    let has = |s: &str| n.contains(s);
    let (g, f) = if has("badlands") || has("mesa") { (0x90814d, 0x9e814d) }
        else if has("desert") || has("savanna") || has("nether") || has("wastes") { (0xbfb755, 0xaea42a) }
        else if has("mangrove") { (0x6a7039, 0x8db127) }
        else if has("swamp") { (0x6a7039, 0x6a7039) }
        else if has("dark_forest") || has("roofed") { (0x507a32, 0x59ae30) }
        else if has("sparse_jungle") { (0x64c73f, 0x3eb80f) }
        else if has("jungle") { (0x59c93c, 0x30bb0b) }
        else if has("mushroom") { (0x55c93f, 0x2bbb0f) }
        else if has("cherry") { (0xb6db61, 0xb6db61) }
        else if has("pale") { (0x778272, 0x878d76) }
        else if has("snowy") || has("frozen") || has("ice") || has("cold") || has("grove") { (0x80b497, 0x60a17b) }
        else if has("taiga") || has("windswept") || has("hills") || has("stony") { (0x86b783, 0x68a464) }
        else if has("birch") { (0x88bb67, 0x6ba941) }
        else if has("forest") { (0x79c05a, 0x59ae30) }
        else if has("meadow") { (0x83bb6d, 0x63a948) }
        else if has("ocean") || has("river") { (0x8eb971, 0x71a74d) }
        else if has("beach") || has("plains") { (0x91bd59, 0x77ab2f) }
        else { (0x8eb971, 0x71a74d) };
    (hex(g), hex(f))
}

/// Numeric biome ids used before 1.18, reduced to a name `biome_tint` understands.
pub fn legacy_biome(id: i32) -> &'static str {
    match id & 0x7f {
        0 | 24 | 44..=50 => "ocean", 1 => "plains", 2 | 17 => "desert", 3 | 20 | 25 | 34 => "windswept_hills", 4 | 18 => "forest", 5 | 19 | 32 | 33 => "taiga", 6 => "swamp", 7 => "river", 8 => "nether_wastes",
        10..=13 | 26 | 30 | 31 => "snowy_plains", 14 | 15 => "mushroom_fields", 16 => "beach", 21 | 22 => "jungle", 23 => "sparse_jungle", 27 | 28 => "birch_forest", 29 => "dark_forest", 35 | 36 => "savanna", 37..=39 => "badlands", _ => "ocean",
    }
}

pub fn multiply(c: Rgb, t: Rgb) -> Rgb {
    std::array::from_fn(|i| (c[i] as u32 * t[i] as u32 / 200).min(255) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_names() {
        for n in ["oak_stairs", "stone_brick_stairs", "bricks", "brick_wall", "light_blue_wool", "blue_carpet", "stripped_oak_log", "dark_oak_planks", "waxed_exposed_cut_copper_stairs", "deepslate_diamond_ore", "quartz_stairs", "purpur_slab", "end_stone_bricks", "polished_blackstone_bricks", "nether_bricks", "glass_pane", "light_gray_stained_glass_pane", "oak_wall_sign", "prismarine_bricks", "crimson_stem", "bamboo_block", "stone_slab", "mossy_stone_bricks", "mud_bricks", "deepslate_tiles", "red_bed", "tube_coral_block", "potted_cactus"] {
            assert!(resolve(&format!("minecraft:{n}")).is_some(), "{n}");
        }
        assert_eq!(resolve("minecraft:light_blue_wool").unwrap().rgb, hex(0x2389c6));
        assert!(resolve("somemod:flux_capacitor").is_none());
        for id in 0..=252 {
            if id != 253 && id != 254 {
                for d in 0..16 {
                    let n = legacy_name(id, d);
                    assert!(resolve(&n).is_some(), "{id}:{d} {n}");
                }
            }
        }
    }
    #[test]
    fn unknown_is_reported() {
        let r = Registry::default();
        assert_eq!(r.get("m:zorp").rgb, FALLBACK);
        assert_eq!(r.unknown(), ["m:zorp"]);
    }
}
