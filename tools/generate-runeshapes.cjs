// Pass local copies of https://poe2db.tw/{us,ru}/Runeshape_Combinations, in that order.
const assert = require('node:assert/strict');
const fs = require('node:fs');

function parse(file) {
    const html = fs.readFileSync(file, 'utf8');
    const count = Number(html.match(/<h5 class="card-header">[^<]*?\/(\d+)/)[1]);
    const cards = html.split('<div class="col">').slice(1, count + 1);
    assert.equal(cards.length, count);
    return cards.map(card => {
        const [body] = card.split('</div></div></div></div>');
        const [, reward, level] = body.match(/<div><span>(.*?)<\/span> <span class="default small">Lv([^<]+)/);
        const name = reward.replace(/<[^>]*>/g, '').trim().replace(/\s+x\d+$/, '')
            .replace(/^(5x |5 шт\. )/, '').replace(/^(Greater Exalted Orb|Большая сфера возвышения) \(Level 20\)$/, '$1');
        const quantity = reward.match(/ x(\d+)$/)?.[1] ?? (/^5(x| шт\.)/.test(reward) ? '5' : '1');
        const runes = [...body.matchAll(/href="([^"]+)"[^>]*><img [^>]+data-bs-title="([^"]+)"/g)];
        assert(runes.length >= 2 && runes.length <= 10);
        return {
            name, level, quantity, keys: runes.map(m => m[1]),
            recipe: runes.map(m => m[2].replace(/^Level \d+ - \d+ /, '').trim()
                .replace(/ Rune$/, '').replace(/^Руна /, '')).join(' · '),
        };
    });
}

const en = parse(process.argv[2]);
const ru = parse(process.argv[3]);
assert.equal(en.length, ru.length);
const lines = en.map(({ name, level, quantity, keys, recipe }, i) => {
    const other = ru[i];
    assert.deepEqual([level, quantity, keys], [other.level, other.quantity, other.keys]);
    return [name, other.name.replace('(Level ', '(уровень '), quantity, level, recipe, other.recipe].join('\t');
});
fs.writeFileSync('data/runeshapes.tsv', lines.join('\n') + '\n');
