<?php
// SPDX-License-Identifier: AGPL-3.0-only
// The shop button (task 2.63, ADR 0091) from the checkout to the paid order,
// against a stand-in for the parts of WordPress and WooCommerce it uses and
// a made-up node. Run: php integrations/wordpress/tests/shop-button.php

error_reporting(E_ALL);
set_error_handler(function ($no, $text, $file, $line) {
    throw new ErrorException($text, 0, $no, $file, $line);
});
define('ABSPATH', __DIR__);
define('DAY_IN_SECONDS', 86400);

// ---------------------------------------------------------------- the stand-in

$w = (object) array('hooks' => array(), 'options' => array(), 'transients' => array(), 'locale' => 'en_US', 'posts' => array(), 'node' => null,
    'orders' => array(), 'products' => array(), 'cart' => array(), 'errors' => array(), 'cron' => array(), 'pay' => 0, 'mails' => array(), 'forgot' => array(), 'download' => null);

function add_action($name, $fn, $at = 10, $args = 1) { $GLOBALS['w']->hooks[$name][] = $fn; }
function add_filter($name, $fn, $at = 10, $args = 1) { add_action($name, $fn); }
function fire($name, ...$a) { $r = null; foreach ($GLOBALS['w']->hooks[$name] ?? array() as $fn) { $r = $fn(...$a); } return $r; }
function get_option($k, $d = false) { return $GLOBALS['w']->options[$k] ?? $d; }
function update_option($k, $v, $load = null) { $GLOBALS['w']->options[$k] = $v; }
function clean_post_cache($id) {}
function wp_mail($to, $title, $text) { $GLOBALS['w']->mails[] = $title; }
function add_option($k, $v) { $GLOBALS['w']->options[$k] = $v; }
function get_transient($k) { return $GLOBALS['w']->transients[$k] ?? false; }
function set_transient($k, $v, $s) { $GLOBALS['w']->transients[$k] = $v; }
function determine_locale() { return $GLOBALS['w']->locale; }
function number_format_i18n($n, $d) { return number_format($n, $d, $GLOBALS['w']->locale === 'de_DE' ? ',' : '.', ''); }
function esc_html($t) { return htmlspecialchars($t, ENT_QUOTES); }
function esc_attr($t) { return htmlspecialchars($t, ENT_QUOTES); }
function esc_url($t) { return htmlspecialchars($t, ENT_QUOTES); }
function wp_json_encode($v) { return json_encode($v); }
function wp_unslash($v) { return stripslashes($v); }
function sanitize_text_field($v) { return trim(strip_tags($v)); }
function absint($v) { return abs((int) $v); }
function get_query_var($k) { return $GLOBALS['w']->pay; }
function get_bloginfo($k) { return 'Ewa’s Laden &amp; Söhne'; } // as WordPress keeps it
function plugins_url($p, $f) { return 'https://shop.example/p/' . $p; }
function rest_url($p) { return 'https://shop.example/wp-json/' . $p; }
function add_query_arg($k, $v, $u) { return $u . (str_contains($u, '?') ? '&' : '?') . $k . '=' . rawurlencode($v); }
function register_rest_route($ns, $route, $a) { $GLOBALS['w']->route = $a; }
function register_deactivation_hook($f, $fn) {}
function wp_next_scheduled($n) { return $GLOBALS['w']->cron[$n] ?? false; }
function wp_schedule_event($t, $r, $n) { $GLOBALS['w']->cron[$n] = $t; }
function wc_add_notice($t, $k) { $GLOBALS['w']->errors[] = $t; }
function woocommerce_wp_text_input($a) { $GLOBALS['w']->field = $a; }
function is_wp_error($x) { return $x instanceof WP_Error; }
function wp_remote_retrieve_response_code($a) { return $a['code']; }
function wp_remote_retrieve_body($a) { return $a['body']; }
function wp_remote_post($url, $a) { $GLOBALS['w']->posts[] = $url; return ($GLOBALS['w']->node)($url, json_decode($a['body'], true)); }
function wc_get_product($id) { return $GLOBALS['w']->products[$id] ?? false; }
function wc_get_order($id) { return $GLOBALS['w']->orders[$id] ?? false; }
function wc_get_orders($q) {
    $all = array_values(array_filter($GLOBALS['w']->orders, fn($o) => $o->get_payment_method() === $q['payment_method'] && in_array('wc-' . $o->status, $q['status'], true)));
    usort($all, fn($x, $y) => $y->id <=> $x->id);
    return array_map(fn($o) => $q['return'] === 'ids' ? $o->id : $o, array_slice($all, ($q['paged'] - 1) * $q['limit'], $q['limit']));
}
/** The table of options, for the turns: one row per name. */
$wpdb = new class {
    public $options = 'wp_options';
    public function prepare($sql, ...$a) { return array($sql, $a); }
    public function get_var($q) { return $GLOBALS['w']->options[$q[1][0]] ?? null; }
    public function query($q)
    {
        list($sql, $a) = $q;
        $o = &$GLOBALS['w']->options;
        if (str_starts_with($sql, 'INSERT IGNORE')) { if (isset($o[$a[0]])) { return 0; } $o[$a[0]] = $a[1]; return 1; }
        if (str_starts_with($sql, 'UPDATE')) { if (($o[$a[1]] ?? null) !== $a[2]) { return 0; } $o[$a[1]] = $a[0]; return 1; }
        if (($o[$a[0]] ?? null) !== $a[1]) { return 0; }
        unset($o[$a[0]]);
        return 1;
    }
};
/** One permission to download per order; the caches that were asked to forget an order. */
class Download { public $expires = 5, $saved = false; public function get_product_id() { return 1; } public function set_access_expires($t) { $this->expires = $t; } public function save() { $this->saved = true; } }
class WC_Data_Store
{
    public function __construct(public $what) {}
    public static function load($what) { return new self($what); }
    public function clear_cached_data($ids) { $GLOBALS['w']->forgot = $ids; }
    public function get_downloads($q) { return array($GLOBALS['w']->download); }
}
function WC()
{
    return new class {
        public $cart;
        public function __construct() { $this->cart = new class { public function get_cart() { return $GLOBALS['w']->cart; } public function empty_cart() { $GLOBALS['w']->cart = array(); } }; }
        public function mailer() { return new class { public function customer_invoice($o) { $GLOBALS['w']->mails[] = 'links ' . $o->get_id() . ($o->is_download_permitted() ? ' open' : ' closed'); } }; }
    };
}
class WP_Error { public function __construct(public $code = '', public $text = '', public $data = array()) {} }
class WP_REST_Response { public $headers = array(); public function __construct(public $data) {} public function header($k, $v) { $this->headers[$k] = $v; } }
class WC_Admin_Settings { public static function add_error($t) { $GLOBALS['w']->errors[] = $t; } }
class WC_Payment_Gateway
{
    public $id, $title, $description, $method_title, $method_description, $has_fields, $supports, $form_fields, $settings;
    public function init_settings() { $this->settings = get_option('woocommerce_' . $this->id . '_settings', array()); }
    public function get_option($k) { return $this->settings[$k] ?? $this->form_fields[$k]['default']; }
    public function get_return_url($o) { return 'https://shop.example/thanks/' . $o->get_id(); }
    public function process_admin_options() {}
}
class Meta
{
    public $meta = array();
    public function get_meta($k) { return $this->meta[$k] ?? ''; }
    public function update_meta_data($k, $v) { $this->meta[$k] = $v; }
    public function read_meta_data($force) {}
}
class Product extends Meta
{
    public function __construct(public $id, $price, public $sent = false, public $parent = 0) { if ($price !== null) { $this->meta['_capita_price'] = $price; } $GLOBALS['w']->products[$id] = $this; }
    public function get_id() { return $this->id; }
    public function get_parent_id() { return $this->parent; }
    public function get_download_expiry() { return 3; }
    public function needs_shipping() { return $this->sent; }
}
class WC_Order extends Meta {}
class Order extends WC_Order
{
    /** As WooCommerce: a processing or completed order, and what the filter says. */
    public function is_download_permitted() { return fire('woocommerce_order_is_download_permitted', in_array($this->status, array('processing', 'completed'), true), $this); }
    public function has_downloadable_item() { return true; }
    public $status = 'pending', $notes = array(), $transaction = '', $saved = array();
    public function __construct(public $id, public $lines) { $GLOBALS['w']->orders[$id] = $this; }
    public function get_id() { return $this->id; }
    public function get_order_number() { return 'A-' . $this->id; }
    public function get_order_key() { return 'wc_order_key' . $this->id; }
    public function get_payment_method() { return 'capita_shop'; }
    public function get_items() { return array_map(fn($l) => new class($l) { public function __construct(private $l) {} public function get_product() { return $this->l[0]; } public function get_quantity() { return $this->l[1]; } }, $this->lines); }
    public function has_status($s) { return in_array($this->status, (array) $s, true); }
    public function update_status($s, $note = '') { $old = $this->status; $this->status = $s; $this->save(); if ($old === $s) { return; } if ($note !== '') { $this->notes[] = $note; } fire('woocommerce_order_status_changed', $this->id, $old, $s, $this); }
    public function add_order_note($t) { $this->notes[] = $t; }
    public function save() { $this->saved = $this->meta; }
    public function payment_complete($id) { $this->transaction = $id; $this->status = 'processing'; $this->save(); }
}

$count = 0;
function same($is, $should, $what)
{
    $GLOBALS['count']++;
    if ($is !== $should) {
        fwrite(STDERR, "✖ $what\n  is:     " . var_export($is, true) . "\n  should: " . var_export($should, true) . "\n");
        exit(1);
    }
}

require __DIR__ . '/../shop-button/shop-button.php';
fire('plugins_loaded');

// ---------------------------------------------------------------- the ledger's bytes

$v = json_decode(file_get_contents(__DIR__ . '/../../../app/tests/market-vectors.json'), true);
$hex = fn($t) => hex2bin(substr($t, 2));
same('0x' . bin2hex(capita_shop_at_purchase(300)), $v['at']['purchase300'], 'the address of a purchase');
same('0x' . bin2hex(capita_shop_at_first($hex($v['account']))), $v['at']['first'], 'the address of a first key');
same('0x' . bin2hex(capita_shop_at_order($hex($v['first']), str_repeat("\x04", 32))), $v['at']['order'], 'the address of an order');
foreach ($v['purchases'] as $i => $p) {
    $sale = capita_shop_purchase($hex($p));
    same($sale['stage'], CAPITA_SHOP_STAGES[$i], 'the stage');
    same(array($sale['cents'], $sale['buyer'], $sale['order']), array(123456, str_repeat('01', 32), str_repeat('04', 32)), 'the purchase');
}
foreach (array('', substr($hex($v['purchases'][0]), 1), $hex($v['purchases'][0]) . "\0") as $bad) {
    try { capita_shop_purchase($bad); same(true, false, 'other bytes are refused'); } catch (UnexpectedValueException $e) { $count++; }
}

// ---------------------------------------------------------------- a made-up node

$SHOP = str_repeat('0b', 32);
$OLD = str_repeat('0f', 32);
class Ledger
{
    public $state = array(), $final = array(), $down = false, $asked = array();
    /** Everything so far is final. */
    public function seal() { $this->final = $this->state; }
    public function put($at, $bytes) { $this->state[bin2hex($at)] = $bytes; }
    public function answer($ask)
    {
        $this->asked[] = $ask['method'];
        if ($this->down) { return new WP_Error(); }
        $head = '0x' . str_repeat('77', 32);
        if ($ask['method'] === 'chain_getFinalizedHead') { $r = $head; }
        elseif ($ask['params'][1] !== $head) { return array('code' => 200, 'body' => '{"error":{}}'); }
        else { $b = $this->final[substr($ask['params'][0], 2)] ?? null; $r = $b === null ? null : '0x' . bin2hex($b); }
        return array('code' => 200, 'body' => json_encode(array('jsonrpc' => '2.0', 'id' => 1, 'result' => $r)));
    }
}
function buy($ledger, $first, $number, $order, $item, $cents, $way = 0, $stage = 0, $bought = null)
{
    $ledger->put(capita_shop_at_order(hex2bin($first), hex2bin($order)), pack('P', $number));
    $ledger->put(capita_shop_at_purchase($number), str_repeat("\x01", 32) . hex2bin($first) . hex2bin($item) . hex2bin($order)
        . pack('P', $cents) . chr($way) . chr($stage) . "\0" . pack('P', $bought ?? time()) . pack('P', 2));
}
$a = new Ledger();
$b = new Ledger();
$w->node = fn($url, $ask) => ($url === 'https://a.example' ? $a : $b)->answer($ask);

// ---------------------------------------------------------------- settings

$link = 'https://systr.app/?give=' . rawurlencode("capita:pay?a=$SHOP&s=" . rawurlencode('https://service.example/') . '&n=Ewa');
same(capita_shop_account($link), array('account' => $SHOP, 'service' => 'https://service.example/'), 'the account of a kudos link');
same(capita_shop_account("capita:pay?a=$SHOP"), array('account' => $SHOP, 'service' => ''), 'the account of a payment code');
foreach (array('', 'https://evil.example/?give=x', 'capita:pay?a=12', 'capita:pay?a[]=1', "capita:order?a=$SHOP") as $no) {
    same(capita_shop_account($no), null, "no account: $no");
}
same(capita_shop_nodes("https://a.example\nhttp://b.example ftp://c\n http://127.0.0.1:9944 https://a.example"), array('https://a.example', 'http://127.0.0.1:9944'), 'only https nodes');
foreach (array('12.50' => 1250, '12,5' => 1250, '3' => 300, '0' => null, '0.00' => null, '-1' => null, '1.234' => null, '' => null, '1e3' => null, '99999999' => null) as $text => $cents) {
    same(capita_shop_cents($text), $cents, "a price: $text");
}
$gateway = new Capita_Shop_Gateway();
same($gateway->is_available(), false, 'off until set up');
$w->options['woocommerce_capita_shop_settings'] = array('enabled' => 'yes', 'link' => $link, 'nodes' => "https://a.example\nhttps://b.example");
same($gateway->validate_link_field('link', 'nonsense'), '', 'a wrong link is not kept');
same(count($w->errors), 1, 'and said');
same($gateway->validate_nodes_field('nodes', "http://x.example\nhttps://a.example"), 'https://a.example', 'a wrong node is not kept');

// ---------------------------------------------------------------- what can be paid

$song = new Product(1, '5.00');
$book = new Product(2, '2,50');
$mug = new Product(3, '4.00', true);
$plain = new Product(4, null);
$size = new Product(5, null, false, 1); // a variation has the price of its product
$cart = fn(...$l) => $w->cart = array_map(fn($x) => array('data' => $x[0], 'quantity' => $x[1]), $l);
$cart(array($song, 1), array($book, 2));
same($gateway->is_available(), true, 'offered for goods with a price');
$cart(array($song, 1), array($plain, 1));
same($gateway->is_available(), false, 'one without a price: not offered');
$cart(array($mug, 1));
same($gateway->is_available(), false, 'goods that are sent: off by default');
$cart();
same($gateway->is_available(), false, 'an empty cart');
same(capita_shop_price(array(array($size, 2)), false, 300), array('cents' => 1000, 'delivery' => 'digital'), 'variations');
same(capita_shop_price(array(array($mug, 2), array($song, 1)), true, 300), array('cents' => 1600, 'delivery' => 'shipping'), 'the effort fee, once');
foreach (array(array(array($song, 1.5)), array(array($song, 0)), array(array($song, 9999999)), array(array(false, 1))) as $no) {
    same(capita_shop_price($no, true, 300), null, 'no price');
}

// ---------------------------------------------------------------- an order is paid

$order = new Order(10, array(array($song, 1), array($book, 2)));
$done = $gateway->process_payment(10);
same(array($done['result'], $order->status), array('success', 'on-hold'), 'ordered');
// The number number `$i` of an order, and what is asked for under it.
$ref_of = fn($o, $i = 0) => array_keys($o->meta['_capita_refs'])[$i];
$item_of = fn($o, $i = 0) => array_values($o->meta['_capita_refs'])[$i]['item'];
$check = fn($o, $asks) => capita_shop_alone($o->id, fn($now) => capita_shop_check($now, $asks, capita_shop_settings()['salt']));
$ref = $ref_of($order);
$item = $item_of($order);
$code = capita_shop_code($order, capita_shop_name());
parse_str(substr($code, strlen('capita:order?')), $q);
same($q, array('a' => $SHOP, 'o' => $ref, 'i' => $item, 'c' => '1000', 'd' => 'digital', 'n' => 'Ewa’s Laden & Söhne', 'r' => 'A-10', 's' => 'https://service.example/'), 'the code');
same(preg_match('/^[0-9a-f]{64}$/', $ref . '') . preg_match('/^[0-9a-f]{64}$/', $item), '11', '32 bytes each');
ob_start();
$gateway->page(10);
$page = ob_get_clean();
same(substr_count($page, esc_attr(capita_shop_link($order, capita_shop_name()))), 2, 'the page shows code and link');
same(str_contains($page, 'It asks for 10.00 Givens'), true, 'and the amount');
$asks = capita_shop_asks(array('https://a.example', 'https://b.example'));
same($check($order, $asks), 'wait', 'not paid yet');

// The account of the shop has a new key since: orders are under the first.
foreach (array($a, $b) as $l) {
    $l->put(capita_shop_at_first(hex2bin($SHOP)), hex2bin($OLD));
    buy($l, $OLD, 300, $ref, $item, 1000);
}
same($check($order, $asks), 'wait', 'in a block, not final');
$a->seal();
same($check($order, $asks), 'failed', 'one node is behind: no answer yet');
$b->seal();
$b->down = true;
same($check($order, $asks), 'failed', 'one node is down');
same($order->status, 'on-hold', 'nothing happened to the order');
$b->down = false;

fire('rest_api_init');
$request = new class(array('id' => '10')) extends ArrayObject { public $key = 'wrong', $ref = ''; public function get_param($k) { return $this->$k; } };
same(($w->route['callback'])($request)->data, array('status' => 404), 'the page of somebody else');
$request->key = 'wc_order_key10';
$request->ref = $ref;
$w->orders[11] = new class { public function get_payment_method() { return ''; } }; // WooCommerce answers a refund here
$request['id'] = '11';
same(($w->route['callback'])($request)->data, array('status' => 404), 'a refund is no order');
unset($w->orders[11]);
$request['id'] = '10';
$before = count($w->posts);
same(($w->route['callback'])($request)->data, array('state' => 'paid'), 'paid');
$asked = count($w->posts);
same(($w->route['callback'])($request)->data, array('state' => 'paid'), 'asked again');
same(array($asked > $before, count($w->posts)), array(true, $asked), 'the nodes are asked once');
same(array($order->status, $order->transaction, $order->saved['_capita_sale']), array('processing', 'capita-300', '300'), 'WooCommerce goes on');
same(str_contains(end($order->notes), '10.00 Givens'), true, 'a note for the owner');
$may = fn($o) => fire('woocommerce_order_is_download_permitted', true, $o);
same($may($order), false, 'no download while the buyer can take the money back');
ob_start();
$gateway->page(10);
fire('woocommerce_admin_order_data_after_billing_address', $order);
$page = ob_get_clean();
same(array(str_contains($page, 'Paid with SysTr'), str_contains($page, 'data-ask'), str_contains($page, 'within 7 days')), array(true, false, true), 'the pages of a paid order');

// ---------------------------------------------------------------- what is no payment of this order

$wrong = array(
    'one cent' => array('cents' => 1), 'other goods' => array('item' => str_repeat('ee', 32)), 'another way' => array('way' => 2),
);
$n = 400;
foreach ($wrong as $what => $x) {
    $o = new Order($n, array(array($song, 1)));
    $gateway->process_payment($n);
    $r = $ref_of($o);
    foreach (array($a, $b) as $l) { buy($l, $OLD, $n, $r, $x['item'] ?? $item_of($o), $x['cents'] ?? 500, $x['way'] ?? 0); $l->seal(); }
    same($check($o, $asks), 'wait', $what);
    same(array($o->status, count($o->meta['_capita_refs']), str_contains(end($o->notes), 'another payment')), array('on-hold', 2, true), "$what: a new number");
    same($check($o, $asks), 'wait', $what);
    same(count($o->meta['_capita_refs']), 2, "$what: only one new number");
    // The buyer pays under the new one.
    foreach (array($a, $b) as $l) { buy($l, $OLD, $n + 50, $ref_of($o, 1), $item_of($o), 500); $l->seal(); }
    same($check($o, $asks), 'paid', "$what: then paid");
    $n++;
}
// A refunded purchase pays nothing.
$o = new Order(20, array(array($song, 1)));
$gateway->process_payment(20);
foreach (array($a, $b) as $l) { buy($l, $OLD, 500, $ref_of($o), $item_of($o), 500, 0, 5); $l->seal(); }
same(array($check($o, $asks), count($o->meta['_capita_refs'])), array('wait', 1), 'refunded');
// Paid after the order was cancelled: a person decides.
$o->status = 'cancelled';
foreach (array($a, $b) as $l) { buy($l, $OLD, 501, $ref_of($o), $item_of($o), 500); $l->seal(); }
same(array($check($o, $asks), $o->status, $o->transaction), array('paid', 'on-hold', ''), 'late');
// Asked for twice with other goods, paid under the first number: the code stays with that one.
$o = new Order(22, array(array($song, 1)));
$gateway->process_payment(22);
$first = $ref_of($o);
$o->lines = array(array($song, 2));
$gateway->process_payment(22);
same(count($o->meta['_capita_refs']), 2, 'other goods, another number');
$gateway->process_payment(22);
same(count($o->meta['_capita_refs']), 2, 'the same goods, the same number');
foreach (array($a, $b) as $l) { buy($l, $OLD, 502, $first, $item_of($o), 500); $l->seal(); }
same(array($check($o, $asks), $o->status, $o->transaction, str_contains(implode($o->notes), 'was changed after')), array('paid', 'on-hold', '', true), 'paid for what the order does not hold any more: a person decides');
parse_str(substr(capita_shop_code($o, 'x'), strlen('capita:order?')), $q);
same(array($q['o'], $q['c'], capita_shop_ref($o)), array($first, '500', $first), 'the code is that of the payment');
// Cancelled in WooCommerce while the money is held: said, once.
$o->update_status('cancelled');
same(str_contains(end($o->notes), 'does not give them back'), true, 'the owner is told to give it back');

// Two at a time: the second waits, one that was cut off holds nobody up for ever.
$o = new Order(23, array(array($song, 1)));
$gateway->process_payment(23);
same(capita_shop_alone(23, fn($now) => array($check($o, $asks), $gateway->process_payment(23)['result'])), array(null, 'failure'), 'one at a time');
same($check($o, $asks), 'wait', 'then the next');
same($w->forgot, array(23), 'read from the database');
$w->options['capita_shop_turn_23'] = (time() - 1) . '-dead';
same($check($o, $asks), 'wait', 'a turn that ran out');
same(isset($w->options['capita_shop_turn_23']), false, 'and nothing is left');
try { capita_shop_alone(23, function () { throw new LogicException('x'); }); } catch (LogicException $e) { $count++; }
same(isset($w->options['capita_shop_turn_23']), false, 'also after an error');

// The clock made the new number: the open page learns it all the same.
$request['id'] = '23';
$request->key = 'wc_order_key23';
$request->ref = $ref_of($o);
same(($w->route['callback'])($request)->data, array('state' => 'wait'), 'the page shows the newest');
foreach (array($a, $b) as $l) { buy($l, $OLD, 503, $ref_of($o), $item_of($o), 1); $l->seal(); }
$check($o, $asks);
same(($w->route['callback'])($request)->data, array('state' => 'again'), 'a new code');
ob_start();
fire('woocommerce_admin_order_data_after_billing_address', $o);
$page = ob_get_clean();
same(array(substr_count($page, $ref_of($o)), str_contains($page, 'else’s payment')), array(1, true), 'the owner gets the code to give the other payment back');

// Without any node nothing is ever paid.
$o = new Order(21, array(array($song, 1)));
$gateway->process_payment(21);
same($check($o, array()), 'failed', 'no node');

// ---------------------------------------------------------------- after the payment, by the clock

fire('init');
same(isset($w->cron['capita_shop_look']), true, 'the clock is set');
$stage = function ($s, $bought = null) use ($a, $b, $OLD, $ref, $item) { foreach (array($a, $b) as $l) { buy($l, $OLD, 300, $ref, $item, 1000, 0, $s, $bought); $l->seal(); } capita_shop_look(); };
$stage(0, time() - 3 * 86400);
same(count($w->mails), 0, 'no reminder yet');
$stage(0, time() - 5 * 86400);
capita_shop_look();
same($w->mails, array('Order A-10: please say in SysTr that it is on its way'), 'one reminder, and no links yet');
$w->download = new Download();
$stage(1);
same(array($w->mails[1], $w->download->saved, $w->download->expires > time() + 2 * 86400), array('links 10 open', true, true), 'the buyer gets the links, and the days count from now');
same(end($order->notes), 'SysTr: marked as sent or ready.', 'sent');
same($may($order), true, 'then the download opens');
$notes = count($order->notes);
capita_shop_look();
same(count($order->notes), $notes, 'said once');
$stage(2);
same(str_contains(end($order->notes), 'something is wrong'), true, 'a complaint');
// Both nodes lie behind: no sale to be seen, and that is not an end.
$kept = array($a->final, $b->final);
$a->final = $b->final = array();
capita_shop_look();
same(array($order->meta['_capita_stage'], $order->status), array('complained', 'processing'), 'nothing to be seen is no end');
list($a->final, $b->final) = $kept;
capita_shop_look();
same($order->meta['_capita_missing'], 0, 'there again');
$stage(5);
same(array($order->status, end($order->notes)), array('refunded', 'The buyer has the Givens back.'), 'given back');
ob_start();
$gateway->page(10);
$page = ob_get_clean();
same(array(str_contains($page, 'order='), str_contains($page, 'has the Givens back')), array(false, true), 'no code any more: it would be paid again');
// Gone for days: a person looks.
$gone = $w->orders[401];
same($gone->meta['_capita_stage'], 'waiting', 'a paid one');
$a->final = $b->final = array();
$gone->meta['_capita_missing'] = time() - 4 * 86400;
capita_shop_look();
same(array($gone->meta['_capita_stage'], str_contains(end($gone->notes), 'does not show')), array('over', true), 'over');
// Many orders: each has its turn.
$w->orders = array();
for ($i = 1000; $i < 1060; $i++) { new Order($i, array(array($song, 1))); $gateway->process_payment($i); }
$w->options['capita_shop_page_open'] = 1;
$posts = array();
foreach (array(25, 50, 60) as $sum) {
    capita_shop_look();
    $posts[] = $w->options['capita_shop_page_open'];
}
same($posts, array(2, 3, 1), 'page after page, then from the start');

// ---------------------------------------------------------------- texts and the product field

$t = capita_shop_texts();
same(array_keys($t['en']), array_keys($t['de']), 'both languages have every text');
foreach ($t as $lang => $all) { foreach ($all as $k => $x) { same(trim($x) !== '' && !preg_match('/\b(SysTr|Givens|du|dein)\b/', $x), true, "$lang $k"); } }
$w->locale = 'de_DE';
same(capita_shop_text('is_paid'), 'Mit SysTr bezahlt', 'German');
ob_start();
fire('woocommerce_product_options_general_product_data');
ob_end_clean();
same($w->field['label'], 'Preis in Givens', 'the field');
foreach (array('7,5' => '7.50', 'x' => '') as $typed => $kept) {
    $_POST['_capita_price'] = $typed;
    fire('woocommerce_admin_process_product_object', $plain);
    same($plain->meta['_capita_price'], $kept, 'the price is kept');
}
$words = file_get_contents(__DIR__ . '/../../../app/core/words.js');
foreach (CAPITA_SHOP_WORDS as $k => $word) { same((bool) preg_match('/\b' . ($k === 'app' ? 'APP = "' : $k . ': "') . preg_quote($word, '/') . '"/', $words), true, "the name $k is the app's"); }
same(file_get_contents(__DIR__ . '/../shop-button/assets/qrcode.mjs') === file_get_contents(__DIR__ . '/../../../app/vendor/qrcode.mjs'), true, 'the QR code maker is the app\'s');
same(str_contains(file_get_contents(__DIR__ . '/../../../rules/alpha.toml'), "[market.postage.effort_fee]\nvalue = \"3.00\""), true, 'the effort fee is the rule\'s');
echo "✔ shop button: $count checks\n";
