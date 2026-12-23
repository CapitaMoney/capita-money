<?php
/**
 * What the shop reads of the ledger: whether an order is paid.
 *
 * SPDX-License-Identifier: AGPL-3.0-only
 * The purchases of pallet-capita-market (ADR 0057, 0091). The addresses and
 * the bytes are the app's (app/chain/market.js); the tests of both read the
 * same file, written by the runtime (app/tests/market-vectors.json).
 *
 * Nothing here knows WordPress: `$ask` is the way to a node, so the tests
 * run without one.
 */

if (!defined('ABSPATH')) {
    exit;
}

const CAPITA_SHOP_DELIVERY = array('digital', 'pick-up', 'shipping');
const CAPITA_SHOP_STAGES = array('waiting', 'sent', 'complained', 'accepted', 'paid', 'refunded');

/** xxHash64 as the chain writes it: `$rounds` × 8 bytes, seeds 0, 1 …, low byte first. */
function capita_shop_twox($data, $rounds)
{
    $out = '';
    for ($seed = 0; $seed < $rounds; $seed++) {
        $out .= strrev(hash('xxh64', $data, true, array('seed' => $seed)));
    }
    return $out;
}

/** The address of an entry: pallet, item, and each key behind its BLAKE2b-128. */
function capita_shop_entry($item, array $keys)
{
    $at = capita_shop_twox('Market', 2) . capita_shop_twox($item, 2);
    foreach ($keys as $key) {
        $at .= sodium_crypto_generichash($key, '', 16) . $key;
    }
    return $at;
}

function capita_shop_at_first($account)
{
    return capita_shop_entry('First', array($account));
}

function capita_shop_at_order($first, $order)
{
    return capita_shop_entry('Orders', array($first, $order));
}

function capita_shop_at_purchase($number)
{
    $key = pack('P', $number);
    return capita_shop_entry('Purchases', array()) . capita_shop_twox($key, 1) . $key;
}

/** A purchase from its bytes; anything else than the bytes known here throws. */
function capita_shop_purchase($bytes)
{
    $way = strlen($bytes) === 155 ? ord($bytes[136]) : -1;
    $stage = strlen($bytes) === 155 ? ord($bytes[137]) : -1;
    if (!isset(CAPITA_SHOP_DELIVERY[$way], CAPITA_SHOP_STAGES[$stage])) {
        throw new UnexpectedValueException('purchase: not the bytes this plugin knows');
    }
    return array(
        'buyer'    => bin2hex(substr($bytes, 0, 32)),
        'seller'   => bin2hex(substr($bytes, 32, 32)),
        'item'     => bin2hex(substr($bytes, 64, 32)),
        'order'    => bin2hex(substr($bytes, 96, 32)),
        'cents'    => unpack('P', substr($bytes, 128, 8))[1],
        'delivery' => CAPITA_SHOP_DELIVERY[$way],
        'stage'    => CAPITA_SHOP_STAGES[$stage],
        'bought'   => unpack('P', substr($bytes, 139, 8))[1],
    );
}

/**
 * Asks one node, always about a block that is final: what it says cannot be
 * taken back any more.
 */
class Capita_Shop_Node
{
    private $ask;
    private $block = null;

    /** `$ask($method, $params)` answers the `result` of the node or throws. */
    public function __construct(callable $ask)
    {
        $this->ask = $ask;
    }

    /** The bytes at an address, or null. */
    private function read($address)
    {
        if ($this->block === null) {
            $this->block = $this->call('chain_getFinalizedHead', array());
            if (!is_string($this->block) || !preg_match('/^0x[0-9a-f]{64}$/', $this->block)) {
                throw new UnexpectedValueException('node: no final block');
            }
        }
        $value = $this->call('state_getStorage', array('0x' . bin2hex($address), $this->block));
        if ($value === null) {
            return null;
        }
        if (!is_string($value) || !preg_match('/^0x([0-9a-f]{2})*$/', $value)) {
            throw new UnexpectedValueException('node: not a value');
        }
        return (string) hex2bin(substr($value, 2));
    }

    private function call($method, array $params)
    {
        return call_user_func($this->ask, $method, $params);
    }

    /** The purchase that pays an order of this seller (both hex): its number and itself, or null. */
    public function paid($seller, $order)
    {
        $account = hex2bin($seller);
        $first = $this->read(capita_shop_at_first($account));
        $number = $this->read(capita_shop_at_order($first === null ? $account : $first, hex2bin($order)));
        if ($number === null) {
            return null;
        }
        if (strlen($number) !== 8) {
            throw new UnexpectedValueException('order: not the bytes this plugin knows');
        }
        return $this->purchase(unpack('P', $number)[1]);
    }

    /** A purchase by its number, or null (never there, or forgotten after it ended). */
    public function purchase($number)
    {
        $bytes = $this->read(capita_shop_at_purchase($number));
        return $bytes === null ? null : array('number' => $number) + capita_shop_purchase($bytes);
    }
}

/**
 * Asks several nodes the same; the answer counts only if all agree. A node
 * that is down, or behind, throws or differs: then the shop waits.
 *
 * @param callable[] $nodes One `$ask` per node.
 */
function capita_shop_agree(array $nodes, callable $question)
{
    if (!$nodes) {
        throw new UnexpectedValueException('no node');
    }
    $answers = array();
    foreach ($nodes as $ask) {
        $answers[] = $question(new Capita_Shop_Node($ask));
    }
    foreach ($answers as $answer) {
        if ($answer !== $answers[0]) {
            throw new UnexpectedValueException('the nodes do not agree (yet)');
        }
    }
    return $answers[0];
}

/** Whether a purchase pays exactly what the order asks; else what differs. */
function capita_shop_differs(array $sale, array $asked)
{
    foreach (array('order', 'item', 'cents', 'delivery') as $what) {
        if ($sale[$what] !== $asked[$what]) {
            return $what;
        }
    }
    return null;
}
