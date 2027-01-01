# Проводка и логика, часть 2: 11 простых плиток в игре

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** OR, NOR, NOT, AND, NAND, XOR, XNOR, буфер, мультиплексор, импульс и повторитель ставятся на любую грань, поворачиваются ключом Create, меняют режим рукой, работают с проводами и обычным редстоуном и горят без пересборки чанка.

**Architecture:** Правила плиток уже есть в ядре `circuit-rules`. Мод учит общий блок «проводка» хранить плитку рядом с проводами, даёт графу входы из мира и отдаёт выходы. Клиент получает для каждой плитки один номер в таблице источников, по битам которого шейдер зажигает дорожки, знак и точки.

**Tech Stack:** Rust 2024, mod API из `core/`, GLSL, Python с Pillow для текстур.

**Spec:** [2027-01-01-circuits-design.md](../specs/2027-01-01-circuits-design.md). Ссылки вида «§7.1» ведут туда.

## Что покрывает план

Простые плитки из шага 4 в §11, поворот ключом и режимы из §7. Не входят, и у каждого будет свой план:

- память (4 плитки), время и датчики, ячейки массива, кабельные плитки;
- сцены Ponder: сразу после этого плана, для проводов и плиток вместе;
- рецепты, очки, движущиеся конструкции. До рецептов плитки есть только в творческом режиме, как сейчас провода.

Состояние плитки в блок (§4.2) здесь не пишется: простая плитка после сбоя сама придёт к верному выходу за свою задержку.
Это понадобится памяти и войдёт в её план.

## Global Constraints

- Ветка `feature/circuits-gates`, папка `D:/Projects/kubache-platform/kubache-mods-circuits`. Не пушить и не сливать без просьбы владельца.
- Не читать и не копировать код Project: Red 1.7.10 (`7616a95`, RPSL). Образец только `origin/1.21.1` (`e631f983`, MIT).
- В публичный репозиторий не попадают адреса, настройки и миры закрытого сервера, а также ванильные текстуры.
- Правок в `core/` и в Create нет.
- Сборки только `--profile fast`. Сборка, игра и замеры через `tools/benchlock.py`, сцены для замеров маленькие.
- Форматировать только свои файлы: `rustfmt --edition 2024 <файл>`.
- В ядре нет типов игры и нет `unsafe`.
- Смена сигнала не пересобирает ни одной секции чанка.
- Сообщение коммита заканчивается строкой `Co-Authored-By: Claude Opus 5.6 <noreply@anthropic.com>`.

## Review Focus

1. «Плитка, камень, плитка» и «плитка, камень, провод»: сигнал проходит, как у повторителей (задача 4).
2. К краю, где стоял рычаг, подвели провод: старый вход забыт, плитка не залипает (задача 4).
3. Горящую плитку повернули или сняли: лампа на старом краю гаснет, в том числе за камнем (задача 4).
4. Плитка переключилась в измерении без игроков: лампа рядом получает сигнал, когда измерение снова тикает (задача 4).
5. Клик пустой рукой приходит и от второй руки, и в чужом привате: режим меняется один раз или не меняется (задача 5).

## Файлы

| Файл | За что отвечает |
| --- | --- |
| `circuits/art/gates.py` (новый) | рисует текстуры и иконки, пишет карту пикселей |
| `circuits/src/gates.txt` (новый, создаёт `gates.py`) | карта пикселей: высота и огонёк |
| `circuits/src/plate.rs` (новый) | форма плитки из карты, биты огоньков |
| `circuits/src/click.rs` (новый) | ключ и рука |
| `circuits/rules/src/{run,gate}.rs` | список плиток, у которых сменились огоньки |
| `circuits/src/parts.rs` | плитка в данных блока, предметы, совместимость граней |
| `circuits/src/place.rs` | установка с поворотом, замена, столкновения |
| `circuits/src/world.rs` | входы и выходы плиток |
| `circuits/src/{net,look,glow}.rs`, шейдеры `glow` | номер плитки, тёмная форма, свечение |

Команды ниже запускаются так. `<дерево>`: `D:/Projects/kubache-platform/circuits-tree`, его `mods/circuits` связан с рабочей папкой.

| Имя | Команда |
| --- | --- |
| тесты ядра | `cargo test -q --manifest-path circuits/rules/Cargo.toml` |
| тесты мода | в `<дерево>`: `python tools/benchlock.py run --mode shared --label circuits-test -- cargo test --profile fast --offline -p circuits --lib` |
| сборка | в `<дерево>`: `python tools/benchlock.py run --mode shared --label circuits-build -- cargo build --profile fast --offline -p kubache --features slim-title`, затем `python tools/stage_create.py --exe-dir core/target/fast` |

Тесты ядра и тесты мода независимы, их запускают одновременно. После тестов мода игру собирают заново: они перезаписывают exe.

---

### Task 1: Текстуры, иконки и карта пикселей

**Files:**
- Create: `circuits/art/gates.py`, `circuits/src/gates.txt`, `circuits/src/plate.rs`, `circuits/assets/kubache_circuits/textures/block/gate/*.png` (52), `circuits/assets/kubache_circuits/textures/item/*_gate.png` (11)
- Modify: `circuits/src/lib.rs` (`mod plate;`), `ASSETS.md` (раздел «Our own pixels»)

**Interfaces:**
- Consumes: `circuit_rules::gate::{Gate, Kind}`; вид из §7.1.
- Produces:

```rust
/// Имя для файлов и предметов: or nor not and nand xor xnor buffer multiplexer pulse_former repeater, в порядке `Kind::ALL`.
pub fn name(kind: Kind) -> &'static str;
/// 16 строк по 16 знаков; строка 0 это край выхода, столбец 15 правый край.
pub fn map(kind: Kind, mode: u8) -> &'static [[u8; 16]; 16];
pub fn height(pixel: u8) -> u8;       // '.' F R B L: 2; '#' s 1 2: 3; t: 4
pub fn lamp(pixel: u8) -> Option<u8>; // F R B L: 0..=3; s t: 4; '1': 5; '2': 6
/// Биты: 0–3 рёбра самой плитки (FRONT, RIGHT, BACK, LEFT), 4 выход, 5 и 6 левый и правый путь мультиплексора.
pub fn lamps(gate: Gate, given: u8, is_lit: bool) -> u8;
```

`given`: рёбра грани с сигналом, `lamps` переводит их в рёбра плитки через `turn`. Файл текстуры: `<name>_<mode>.png`, в карте блок начинается строкой `<name> <mode>`. Тёмная текстура: всё погашено, у повторителя точки до `mode` включительно `e8d9b0`, оба пути мультиплексора `4b2a28`.

- [ ] **Step 1: Написать тесты** в `plate.rs`:

```rust
#[test]
fn traces_reach_the_edges_that_work() {
    for (kind, mode) in all() {
        let (gate, map) = (Gate { kind, turn: 0, mode }, map(kind, mode));
        let works = gate.inputs() | gate.outputs();
        for (r, (x, y)) in [(7, 0), (15, 7), (7, 15), (0, 7)].into_iter().enumerate() {
            let is_trace = map[y][x] == b"FRBL"[r];
            assert_eq!(is_trace, works >> r & 1 == 1, "{kind:?} {mode} {r}");
        }
    }
}
#[test]
fn a_turned_gate_lights_its_own_edges() {
    // BACK плитки с turn 1 смотрит в ребро грани 3.
    let gate = Gate { kind: Kind::Or, turn: 1, mode: 0 };
    assert_eq!(lamps(gate, 1 << 3, false), 1 << 2);
    assert_eq!(lamps(gate, 0, true), 1 << 4 | 1 << 0);
}
#[test]
fn the_multiplexer_shows_its_choice() {
    let gate = Gate { kind: Kind::Multiplexer, turn: 0, mode: 0 };
    assert_eq!(lamps(gate, 0, false) >> 5, 0b10);
    assert_eq!(lamps(gate, 1 << 2, false) >> 5, 0b01);
}
```

  Ещё два: `every_mode_has_its_map_and_texture` (52 пары, PNG 16×16) и `a_switched_off_input_is_dark` (OR с `mode` 1: сигнал на правом краю не зажигает ничего).
- [ ] **Step 2: Запустить тесты мода.** Ожидание: не собирается, нет `plate::map`.
- [ ] **Step 3: Написать `gates.py`.** Запуск: `python gates.py [preview.png]`. Маски знаков и цвета взять из утверждённого эскиза, `docs/superpowers/specs/circuits-gates/sketch.py`, функция `gate`, стиль `A`. Иконка: вид на плитку в покое с `mode` 0, у NOR, NAND, XNOR и NOT выход горит. Повторный запуск даёт те же байты.
- [ ] **Step 4: Запустить `gates.py`**, сравнить `preview.png` с `docs/superpowers/specs/circuits-gates/gates.png` глазами. Ожидание: те же знаки, дорожки и цвета.
- [ ] **Step 5: Написать `plate.rs`.** Карта через `include_str!("gates.txt")`, разбор один раз в `OnceLock`.
- [ ] **Step 6: Запустить тесты мода.** Ожидание: зелёные.
- [ ] **Step 7: Коммит** `Draw the plates and icons of the simple gates`.

---

### Task 2: Ядро: какие плитки сменили огоньки

**Files:**
- Modify: `circuits/rules/src/run.rs`, `circuits/rules/src/gate.rs`, `circuits/rules/src/graph.rs`
- Test: `circuits/rules/src/run.rs`

**Interfaces:**
- Produces, в `impl Circuits`:

```rust
/// Рёбра грани, на которые плитка получает сигнал, по последнему чтению.
pub fn inputs_on(&self, at: Place) -> u8;
pub fn is_lit(&self, at: Place) -> bool;
/// Плитки, у которых с прошлого вызова сменилось `inputs_on` или `is_lit`. Снятых здесь нет.
pub fn take_moved_gates(&mut self) -> BTreeSet<Place>;
```

`Memory` получает поле `seen: u8`. Оно не сохраняется: после загрузки плитка читает входы заново.

- [ ] **Step 1: Написать тесты.**
  - `an_input_is_seen_at_once_and_the_output_after_the_delay`: буфер, `set_input(Port { at, edge: Some(2) }, 255)`, `run(0)`: `inputs_on == 0b100`, `!is_lit`, в `take_moved_gates` одна плитка; повторный вызов пуст; `run(2)`: `is_lit`, снова одна плитка.
  - `a_wire_taken_away_darkens_the_input`: провод с входом 255 у заднего края, снять провод, `settle`: `inputs_on == 0`, плитка названа.
  - `a_loaded_gate_knows_its_inputs`: `encode`, `decode`, `run`: `inputs_on` тот же, что до записи.
  - `a_quiet_gate_is_not_named`: 200 тиков без событий, каждый вызов пуст.
- [ ] **Step 2: Запустить тесты ядра.** Ожидание: не собирается, нет `inputs_on`.
- [ ] **Step 3: Написать код.** `seen` обновляется там, где `settle` читает `given`, и перед ответом `run` для переключённых плиток. Плитка после `decode` и после смены связей должна попасть в `pokes`.
- [ ] **Step 4: Запустить тесты ядра.** Ожидание: зелёные, все прежние 54 тоже.
- [ ] **Step 5: Коммит** `Name the gates whose lights changed`.

---

### Task 3: Плитка в блоке: данные, предметы, установка

**Files:**
- Modify: `circuits/src/parts.rs`, `place.rs`, `debug.rs`, `net.rs` и `look.rs` (только новое имя поля), `circuits/assets/kubache_circuits/lang/{en_us,ru_ru}.json`
- Create: `circuits/data/kubache_circuits/sunrise/item/*_gate.json`, `circuits/assets/kubache_circuits/{items,models/item}/*_gate.json` (по 11, образец: файлы `red_alloy_wire`)

**Interfaces:**
- Consumes: `plate::name`.
- Produces:

```rust
pub struct Laid { pub part: Part, pub arms: u8, pub round: u8 }   // вместо `wire: Wire`; у плитки arms и round равны 0
pub const PARTS: usize = WIRES + 11;
pub fn part(number: usize) -> Part;   // 0..WIRES провода как раньше, дальше Kind::ALL с turn 0 и mode 0
pub fn number(part: Part) -> usize;
pub fn item_id(part: Part) -> String; // "kubache_circuits:or_gate"
pub fn height(part: Part) -> f64;     // плитка 2/16
impl Parts {
    pub fn put(&mut self, at: Slot, part: Part) -> Result<(), Taken>;
    pub fn take(&mut self, at: Slot) -> Option<Laid>;
    /// Ставит на место детали такую же с другим поворотом или режимом; `false`, если там не она.
    pub fn replace(&mut self, at: Slot, part: Part) -> bool;
    pub fn collision(&self) -> Vec<[f64; 6]>;
}
// place.rs
pub fn put(host, level, pos, slot, part: Part) -> Result<(), Refused>;
pub fn take(host, level, pos, slot, drop: bool) -> Option<Part>;
pub fn replace(host: &mut dyn ServerHost, level: LevelRef, pos: Pos, slot: Slot, part: Part) -> bool;
/// Ребро грани, в которое сильнее всего смотрит игрок: туда и выход. При равенстве меньшее.
pub fn turn_for(face: Side, look: [f64; 3]) -> u8;
```

Данные плитки: `id`, `turn: Byte`, `mode: Byte`. Поворот больше 3 или режим вне `modes()` это деталь из будущей версии: остаётся как есть (`Held::Unknown`). Форма: одна коробка 16×16×2 на своей грани, она же столкновение.

Названия предметов, русские и английские:

| Предмет | ru | en |
| --- | --- | --- |
| `or_gate`, `nor_gate`, `and_gate`, `nand_gate`, `xor_gate`, `xnor_gate`, `not_gate` | Плитка OR, NOR, AND, NAND, XOR, XNOR, NOT | OR Gate и так далее |
| `buffer_gate` | Буферная плитка | Buffer Gate |
| `multiplexer_gate` | Плитка-мультиплексор | Multiplexer |
| `pulse_former_gate` | Формирователь импульса | Pulse Former |
| `repeater_gate` | Плитка-повторитель | Repeater Gate |

- [ ] **Step 1: Написать тесты.**

```rust
#[test]
fn gates_survive_their_data() {
    let gate = Part::Gate(Gate { kind: Kind::Repeater, turn: 3, mode: 8 });
    let mut parts = Parts::default();
    parts.put(FLOOR, gate).unwrap();
    let mut data = Compound::new();
    parts.write(&mut data);
    assert_eq!(Parts::read(&data).part(FLOOR).unwrap().part, gate);
}
#[test]
fn two_gates_do_not_share_an_edge() {
    let gate = part(WIRES);
    let mut parts = Parts::default();
    parts.put(FLOOR, gate).unwrap();
    assert_eq!(parts.put(Slot::Face(Side::North), gate), Err(Taken));
    assert_eq!(parts.put(Slot::Face(Side::North), part(0)), Ok(()));
    assert_eq!(parts.put(ROOF, gate), Ok(()));
}
#[test]
fn a_gate_looks_where_the_player_looks() {
    for face in Side::ALL {
        for r in 0..4 {
            let look = edge(face, r).step([0; 3]).map(f64::from);
            assert_eq!(turn_for(face, look), r);
        }
    }
}
```

  Ещё: `a_gate_of_a_later_version_stays_as_it_was` (`mode: 9` у повторителя, `read` и `write` дают те же данные), `only_gates_stop_a_player` (`collision` пуст у проводов, одна коробка у плитки), `replace_keeps_to_its_own_kind` (OR на NOR: `false`). Прежние тесты имён и моделей идут по `0..PARTS`.
- [ ] **Step 2: Запустить тесты мода.** Ожидание: не собирается, `Laid` без поля `part`.
- [ ] **Step 3: Написать код.** `use_on` ставит плитку с `turn_for(грань, view_vector)`. `write` публикует `collision()`. Звук плитки `minecraft:block.stone.place`. Вкладка: плитки сразу после проводов. Номера, которых `look.rs` ещё не рисует, он пропускает.
- [ ] **Step 4: Запустить тесты мода и `python check.py`.** Ожидание: зелёные, `Extension manifests and rule workspace OK`.
- [ ] **Step 5: Коммит** `Place the simple gates on any face`.

---

### Task 4: Плитки и обычный редстоун

**Files:**
- Modify: `circuits/src/world.rs`, `circuits/src/place.rs` (`agree`), `circuits/src/state.rs`

**Interfaces:**
- Consumes: `Circuits::{outputs, set_input, touched}`, `Change::Gate`.
- Produces:

```rust
/// Сильный сигнал наших деталей в блок `pos` со стороны `side`, из графа: мир в это время про них молчит.
pub type Own<'a> = &'a dyn Fn(Pos, Side) -> u8;
/// Вход плитки через ребро, за которым нет нашей детали, 0–255. `None`: блок не загружен.
pub fn read_gate_input(around: &dyn Around, own: Own, pos: Pos, side: Side) -> Option<u8>;
pub fn read_input(around: &dyn Around, own: Own, pos: Pos, face: Side, wire: Wire, open: u8) -> Option<u8>;
/// Что плитка отдаёт за сторону `side`: 15 или 0, сильный и слабый одинаково.
pub fn answer_of_gate(face: Side, outputs: u8, side: Side) -> u8;
```

| Что за ребром входа | Сила |
| --- | --- |
| пусто, вода, наша проводка | 0 |
| пыль уровня L | 17·L |
| прочный блок | 17 · наибольший `direct_signal` шести его соседей, пыль тоже; для наших деталей `own` |
| другое | 17 · `signal` |

Провод за прочным блоком слышит плитки, но, как раньше, не слышит пыль и другие провода. `own` для провода отвечает только за плитки, для плитки за плитки и красный сплав.

Оповещение при `Change::Gate`: сам блок и блок за каждым рабочим краем выхода. Плитка, у которой все выходы упираются в наши детали или в пустоту, мир не будит: эти края хранит `state.joined`. Не загруженный сосед считается слушателем.

- [ ] **Step 1: Написать тесты** на `Fake` и `Redstone` из `world.rs`:
  - `a_gate_reads_what_is_behind_its_edge`: таблица выше, по строке на случай.
  - `a_gate_gives_only_through_its_outputs`: `answer_of_gate(Down, 0b0001, edge(Down, 0)) == 15`; для остальных пяти сторон 0.
  - `gates_hear_each_other_through_stone`: буфер, камень, буфер: рычаг у первого, через 4 тика второй `is_lit`. Так же буфер, камень, красный сплав: сигнал провода 255.
  - `a_wire_in_place_of_a_lever_forgets_the_lever`: вход 255 от рычага, на место рычага ставят тёмный провод, через 2 тика `!is_lit`.
  - `a_turned_gate_lets_go_of_its_lamp`: горящий буфер повернули: `agree` называет старый блок за краем и блок самой плитки. То же для снятого.
  - `a_gate_in_a_sleeping_dimension_is_told_of_later`: `tick_idle` переключил плитку, `Deaf` пуст; `greet` этого измерения называет её блок один раз.
  - `gates_among_wires_do_not_wake_the_world`: генератор из трёх NOT, соединённых проводами: за 100 тиков `tell` ни разу.
  - `a_ring_through_stone_keeps_its_time`: NOT и три буфера по сторонам квадрата 3×3, камни в углах: каждый выход меняется раз в 8 тиков, `state.late` остаётся 0.
- [ ] **Step 2: Запустить тесты мода.** Ожидание: не собирается, нет `read_gate_input`.
- [ ] **Step 3: Написать код.** `listen_at` пишет вход каждого из четырёх рёбер плитки: открытое ребро входа читает мир, остальные получают 0. `tell` добавляет в `heard` плитки и провода вокруг блока, который плитка питает сильно; для красного сплава только плитки. `tick_idle` вместо рассказа миру кладёт блоки в `state.arrived`; `greet` рассказывает и о плитках, не только о `is_watched`. Это меняет прежний тест `a_dimension_without_players_goes_on`: теперь он ждёт рассказа после `greet`. `agree` добавляет в `dark` блоки за всеми четырьмя краями сменившейся плитки.
- [ ] **Step 4: Запустить тесты мода.** Ожидание: зелёные, прежний тест про петлю через пыль тоже.
- [ ] **Step 5: Собрать и проверить в игре** (`benchlock --mode shared --game`): рычаг и лампа у каждого вида; плитка на стене и потолке; «плитка, камень, плитка»; ванильный повторитель до и после; поршень; аналоговый рычаг Create с уровнем 1. После каждой сцены `circuits_debug check` отвечает 0.
- [ ] **Step 6: Коммит** `Let the gates hear the world and answer it`.

---

### Task 5: Ключ и рука

**Files:**
- Create: `circuits/src/click.rs`
- Modify: `circuits/src/lib.rs` (хук `right_click_block`), `circuits/src/place.rs`, `lang/*.json`

**Interfaces:**
- Consumes: `place::{find, take, replace}`, `Parts::hit`, `Gate::next_mode`.
- Produces:

```rust
pub enum Tool { Wrench, Hand, Other }
pub enum Action { Turn(Part), Mode(Part), Take }   // `Part`: какой деталь станет
pub fn action(part: Part, tool: Tool, is_sneaking: bool) -> Option<Action>;
pub enum Reply { Ignore, Do(Action), Refuse }
/// `may`: игроку можно здесь строить. Вторая рука ничего не делает и не даёт поставить блок.
pub fn decide(action: Option<Action>, hand: Hand, may: bool) -> Reply;
pub fn right_click(host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow;
```

| Деталь | Ключ | Ключ + приседание | Пустая рука | Пустая рука + приседание |
| --- | --- | --- | --- | --- |
| плитка с режимами | `Turn`, поворот на 1 | `Take` | ничего | `Mode` |
| повторитель | `Turn` | `Take` | `Mode` | `Mode` |
| XOR, XNOR, мультиплексор, импульс | `Turn` | `Take` | ничего | ничего |
| провод | ничего | `Take` | ничего | ничего |

Ключ: тег предметов `c:tools/wrench`. Хук, а не деталь блока: с приседанием и предметом в руке игра блок не спрашивает.

- [ ] **Step 1: Написать тесты**: `the_table_of_clicks` (все клетки таблицы, `Other` везде `None`), `one_click_changes_a_gate_once` (`decide` с действием: главная рука `Do`, вторая `Refuse`; без права обе `Ignore`; без действия обе `Ignore`), `turning_four_times_comes_back`, `a_gate_keeps_its_signal_when_turned` (горящий буфер повернули в графе: `is_lit` остался).
- [ ] **Step 2: Запустить тесты мода.** Ожидание: не собирается, нет `click`.
- [ ] **Step 3: Написать `right_click`.** Деталь берётся по `hit.point`, `Tool` всегда по главной руке. `Ignore` это `Flow::Continue`, `Refuse` отмена с `Fail`. `may` на сервере: не `is_spectator`, `may_build` и `may_interact_at`. Клиент решает той же `action` по своим данным блока и отвечает `Success`, сервер `SuccessServer`.
- [ ] **Step 4: Действия.** `Take` отдаёт предмет через `give_stack`, в творческом режиме не отдаёт. Звуки: `create:wrench_rotate`, `create:wrench_remove`, `minecraft:block.comparator.click`. После `Mode` надпись над панелью: повторитель `message.kubache_circuits.delay` («Задержка: %s тиков» / «Delay: %s ticks»), остальные `message.kubache_circuits.mode` («Режим %s из %s» / «Mode %s of %s», место в круге `next_mode`).
- [ ] **Step 5: Запустить тесты мода, собрать, проверить в игре** с двумя игроками: вся таблица; щит во второй руке; полный инвентарь при `Take` (предмет падает рядом, не пропадает); наблюдатель и режим приключений ничего не меняют; два игрока крутят одну плитку, `circuits_debug check` отвечает 0.
- [ ] **Step 6: Коммит** `Turn gates with the wrench and set them by hand`.

---

### Task 6: Клиент: плита и огоньки

**Files:**
- Modify: `circuits/src/net.rs`, `look.rs`, `glow.rs`, `shape.rs`, `plate.rs`, `circuits/assets/kubache_circuits/shaders/core/glow.{vsh,fsh}`

**Interfaces:**
- Consumes: `plate::{map, height, lamp, lamps}`, `take_moved_gates`, `inputs_on`, `is_lit`.
- Produces:

```rust
// net.rs, VERSION = "2"
// Look плитки: `wire` это номер `parts::number`, `arms` это `turn | mode << 2`, `sources` один: её номер и 0.
// Сила под этим номером в `Strengths` это `plate::lamps`.
pub fn part_of(look: &Look) -> Option<(Part, u8)>;   // деталь и рёбра, которые огибают угол (у плитки 0)
// plate.rs
pub struct Patch { pub quad: Quad, pub lamp: Option<u8> }
/// Прямоугольники плитки на грани. `is_glow`: только те, у которых есть огонёк.
pub fn patches(face: Side, gate: Gate, is_glow: bool) -> Vec<Patch>;
```

В вершине свечения `Sources.y` это число пар в младших 8 битах и `lamp + 1` в следующих 4; 0 значит провод. Шейдер для огонька 0–4: 255, если бит стоит, иначе 0. Для 5 и 6: 255, если стоит и бит 4; 1, если только он; иначе 0. Единица даёт погашенный тон, так видно выбранный путь.

- [ ] **Step 1: Написать тесты.**
  - `the_front_of_the_plate_faces_its_edge`: для 6 граней и 4 поворотов пиксели `F` лежат у `edge(face, turn)`, пиксели `R` у `edge(face, turn + 1)`, все углы в пределах блока, ничего ниже грани.
  - `a_plate_covers_its_face_once`: сумма площадей верхних прямоугольников равна 256 для всех 52 карт.
  - `a_plate_is_not_a_heap_of_pixels`: не больше 90 прямоугольников тёмной формы на плитку.
  - `a_flip_of_a_gate_sends_one_strength`: рычаг у буфера: в тике входа одна пара, в тике выхода одна пара, `Looks` пуст.
  - `a_signal_does_not_mesh_a_gate_again`: новая сила не добавляет секцию в `dirty`.
  - `a_turned_gate_is_drawn_again`: другой `arms` добавляет.
  - `lamps_in_the_shader_match_the_plate`: формула шейдера на Rust против `plate::lamps` для всех видов, режимов и 16 входов.
  - `a_wire_up_a_wall_stops_at_the_plate`: провод на стене в одном блоке с плиткой: `Form::inside` равно 2.
- [ ] **Step 2: Запустить тесты мода.** Ожидание: не собирается, нет `patches`.
- [ ] **Step 3: Написать `patches`.** Соседние пиксели сливаются жадно в прямоугольники: в тёмной форме по высоте, в свечении по высоте и огоньку. Боковины сливаются вдоль ребра. Список для `(kind, mode)` считается один раз, поворот накладывает `Pen` из `shape.rs`: выход это `along`, правая сторона это `−across`.
- [ ] **Step 4: Научить `net.rs`** плиткам: номер из `told.ready`, новая сила из `take_moved_gates`, сброс номера при снятии. Плитка вне видимых чанков номера не имеет.
- [ ] **Step 5: Научить `look.rs`, `glow.rs` и шейдеры.** Спрайты `kubache_circuits:block/gate/<name>_<mode>` добавить в тот же источник атласа.
- [ ] **Step 6: Запустить тесты мода.** Ожидание: зелёные, включая `glow_formula_matches_the_core`.
- [ ] **Step 7: Собрать и проверить в игре**: 11 плиток на полу, стене и потолке рядом с картинкой из §7.1; все режимы; F3+T; другое измерение и обратно; второй игрок входит на работающую схему; шейдерпак. Генератор 10 секунд: счётчик `MARKED` в `circuits_debug info` не растёт. Снимок отправить владельцу.
- [ ] **Step 8: Коммит** `Draw the gates and light them on the GPU`.

---

### Task 7: Приёмка

**Files:**
- Modify: `docs/circuits-report.md`, `README.md` (строка о плитках), `circuits/src/saved.rs` (тест)

- [ ] **Step 1: Тест** `a_gate_goes_on_after_a_restart` в `saved.rs`: повторитель на 64 тика сохранён на 30-м, загружен, включается на 64-м. Ожидание: зелёный сразу, ядро это уже умеет; красный означает ошибку записи.
- [ ] **Step 2: Собрать чистое дерево** из коммитов в новую папку `compose.py`, сравнить `mods/circuits` с рабочей папкой. Ожидание: одинаковы.
- [ ] **Step 3: Одновременно** прогнать тесты ядра, `python check.py` и `cargo clippy` двух пакетов, затем тесты мода и сборку. Ожидание: зелёные, без предупреждений.
- [ ] **Step 4: Выделенный сервер, два игрока**: сумматор из XOR и AND; генератор; RS-защёлка из двух NOR; схема через границу чанков с одним выгруженным; схема в Нижнем мире без игроков; перезапуск посреди задержки повторителя; аварийная остановка после правки; взрыв и пропажа опоры дают все предметы; вода не смывает. После каждого `circuits_debug check` отвечает 0.
- [ ] **Step 5: Замерить** на быстрой сборке, каждый замер около минуты, против того же мира без плиток: 50 генераторов по 10 плиток (мс на тик, цель до 0,15), 500 плиток в кадре (мс на кадр, цель до 0,5), покой 500 плиток (`circuits_debug info`: ноль тронутых клеток за 200 тиков, время тика как без плиток).
- [ ] **Step 6: Дописать отчёт**: числа с условиями, ответы по `docs/create-port/sim-pipeline.md` движка, что не проверено.
- [ ] **Step 7: Коммит** `Report the simple gates`. Слияние и отправка на GitHub: только по слову владельца.
