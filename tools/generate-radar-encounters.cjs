// Run from the repository root: node tools/generate-radar-encounters.cjs <GGPK tables> [full terrain exports...]
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const root = process.argv[2];
assert(root, 'Supply the GGPK Explorer export directory');
const read = file => fs.readFileSync(path.join(root, file), 'utf8');
const json = file => JSON.parse(read(file));
const areas = json('tables/WorldAreas.json');
const maps = json('tables/EndgameMaps.json');
const monsters = json('tables/MonsterVarieties.json');
const topologies = new Map(json('generation-tables/Topologies.json').map(row => [row.Id, row.DGRFile]));
const build = json('baseline-manifest.json').steam_build_id;
const areaIds = new Set(maps.map(row => row.WorldArea?.Id ?? areas[row.WorldArea?.RowIndex]?.Id));
const byId = new Map(monsters.map(row => [row.Id, row]));
const exact = id => typeof id === 'string' && /^metadata\/monsters\//i.test(id);
const terrainIndex = new Set(read('index-terrain.txt').toLowerCase().split(/\r?\n/));
const tiles = [...terrainIndex].filter(file => {
    if (!file.startsWith('metadata/terrain/') || !file.endsWith('.tdt')) return false;
    const stem = file.slice(file.lastIndexOf('/') + 1, -4);
    return /arena|bossroom|boss_room|bossfight|_boss_?\d*$/.test(stem)
        && !/door|gate|entrance|exit|lift|stairs|leadup|connection|wall|pillar|fence|bridge|ramp|corridor|intro|fill|transition/.test(stem);
});
const terrainExports = process.argv.slice(3).map(folder => {
    const files = fs.readdirSync(folder, { recursive: true, withFileTypes: true })
        .filter(entry => entry.isFile())
        .map(entry => path.relative(folder, path.join(entry.parentPath, entry.name)).replaceAll(path.sep, '/'));
    return { folder, files, fileSet: new Set(files) };
});

function roomArenaTiles(prefix, knownBosses) {
    const result = new Set();
    for (const { folder, files, fileSet } of terrainExports) {
        const rooms = files.filter(file => file.startsWith(prefix) && file.endsWith('.arm.json'));
        if (!rooms.length) continue;
        const indexedRooms = [...terrainIndex].filter(file => file.startsWith(prefix) && file.endsWith('.arm'));
        if (indexedRooms.some(file => !rooms.includes(file + '.json'))) continue;
        const readAsset = file => fs.readFileSync(path.join(folder, file));
        const bossSlots = new Set();
        const otherSlots = new Set();
        for (const file of rooms) {
            const raw = readAsset(file).toString('utf8');
            const room = JSON.parse(raw);
            const hasBoss = room.points_of_interest?.some(group => group.some(poi => {
                const tag = poi.tag?.toLowerCase().replace(/^force:/, '');
                return /^mapboss\d*(?:wg)?$/.test(tag) || knownBosses.has(tag);
            }));
            const slots = hasBoss ? bossSlots : otherSlots;
            for (const match of raw.matchAll(/"slot_tag"\s*:\s*"([\w-]+)"/g)) {
                slots.add(match[1].toLowerCase());
            }
        }
        if (!bossSlots.size) continue;
        const candidates = new Set(files.filter(file => file.startsWith(prefix) && file.endsWith('.tdt')));
        // The same slot can use a tile imported from another terrain folder.
        for (const file of files) {
            if (!file.startsWith(prefix) || !file.endsWith('.tst.json')) continue;
            const tileset = JSON.parse(readAsset(file).toString('utf8'));
            for (const tile of tileset.tdt_files ?? []) {
                const asset = tile.tdt_file?.toLowerCase();
                if (asset && fileSet.has(asset)) candidates.add(asset);
            }
        }
        for (const file of candidates) {
            if (!terrainIndex.has(file) || /door|gate|entrance|exit|stairs|transition/.test(path.basename(file))) continue;
            const bytes = readAsset(file);
            const [model, tag] = bytes.subarray(8, 1024).toString('utf16le').toLowerCase().split('\0');
            if (model.endsWith('.tgt') && bossSlots.has(tag) && !otherSlots.has(tag)) result.add(file);
        }
    }
    return result;
}
const rows = new Set();
const add = (...fields) => {
    assert(fields.every(field => field && !/[\r\n\t]/.test(field)));
    rows.add(fields.join('\t'));
};
for (const area of areas) {
    if (!areaIds.has(area.Id) && area.Act !== 10 && !/^(?:BreachDomain_|RitualLeagueBoss$|ExpeditionSubArea_OlrothBoss$|IncursionTemplePresent$)/.test(area.Id)) continue;
    add(area.Id, 'area');
    const ids = area.Bosses_MonsterVarietiesKeys?.Ids ?? [];
    const knownBosses = new Set(ids.filter(exact).map(id => id.toLowerCase()));
    for (const id of ids) {
        const name = byId.get(id)?.Name;
        if (exact(id) && typeof name === 'string' && name.trim()) {
            add(area.Id, 'boss', id.toLowerCase(), name.trim());
        }
    }
    for (const id of area.Topologies?.Ids ?? []) {
        const graph = topologies.get(id)?.toLowerCase();
        if (!graph?.includes('/graphs/')) continue;
        const prefix = graph.split('/graphs/')[0] + '/';
        for (const tile of tiles) {
            if (tile.startsWith(prefix)) add(area.Id, 'arena', tile);
        }
        for (const tile of roomArenaTiles(prefix, knownBosses)) add(area.Id, 'room_arena', tile);
    }
}
for (const monster of monsters) {
    if (exact(monster.Id) && monster.BossHealthBar === true && monster.Name?.trim()
        && !/\/rogueexiles\/|clone$/i.test(monster.Id)) {
        add('*', 'boss', monster.Id.toLowerCase(), monster.Name.trim());
    }
}
assert([...rows].some(row => row.startsWith('MapMire\tboss\t')));
assert([...rows].some(row => row.startsWith('MapMire\tarena\t')));
fs.writeFileSync('data/radar-encounters.tsv', '# PoE2 Steam build ' + build + ' | tools/generate-radar-encounters.cjs\n' + [...rows].sort().join('\n') + '\n');
console.log(rows.size, 'records');
