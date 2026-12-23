<?php
/**
 * An order of the shop and its payment: what is asked, the code the app
 * reads, and what follows from what the ledger says.
 *
 * SPDX-License-Identifier: AGPL-3.0-only
 */

if (!defined('ABSPATH')) {
    exit;
}

// Kept with an order: every number asked for so far, each with what was
// asked for under it (the newest is on the page); the numbers somebody else
// took; the purchase that paid, its number, where it stood last, since when
// the ledger does not show it, and whether the owner was reminded.
const CAPITA_SHOP_REFS = '_capita_refs';
const CAPITA_SHOP_TAKEN = '_capita_taken';
const CAPITA_SHOP_SALE = '_capita_sale';
const CAPITA_SHOP_PAID_REF = '_capita_paid_ref';
const CAPITA_SHOP_STAGE = '_capita_stage';
const CAPITA_SHOP_MISSING = '_capita_missing';
const CAPITA_SHOP_REMINDED = '_capita_reminded';
/** Stages after which nothing comes any more. */
const CAPITA_SHOP_ENDS = array('paid', 'refunded', 'over');
/** Days without "sent" until the owner is reminded; after 7 the buyer can take the {units} back. */
const CAPITA_SHOP_REMIND_DAYS = 4;
/** Days the ledger has to be without a running purchase until that is believed. */
const CAPITA_SHOP_MISSING_DAYS = 3;

/** "12.50" or "12,5" → 1250; null if it is no price above zero. */
function capita_shop_cents($text)
{
    if (!preg_match('/^\s*(\d{1,7})(?:[.,](\d{1,2}))?\s*$/', (string) $text, $m)) {
        return null;
    }
    $cents = (int) $m[1] * 100 + (int) str_pad(isset($m[2]) ? $m[2] : '', 2, '0');
    return $cents > 0 ? $cents : null;
}

function capita_shop_money($cents)
{
    return number_format_i18n($cents / 100, 2);
}

/** What the shop's owner pasted from the app: account and service of a payment code or kudos link, or null. */
function capita_shop_account($text)
{
    $text = trim((string) $text);
    $web = CAPITA_SHOP_WORDS['web'] . '?give=';
    if (strpos($text, $web) === 0) {
        $text = rawurldecode(substr($text, strlen($web)));
    }
    if (strlen($text) > 2000 || strpos($text, 'capita:pay?') !== 0) {
        return null;
    }
    parse_str(substr($text, strlen('capita:pay?')), $q);
    if (!isset($q['a']) || !is_string($q['a']) || !preg_match('/^[0-9a-f]{64}$/', $q['a'])) {
        return null;
    }
    return array('account' => $q['a'], 'service' => isset($q['s']) && is_string($q['s']) ? $q['s'] : '');
}

/**
 * What these goods cost in cents of the unit, or null when they cannot be
 * paid with the app: a price is missing, or they are sent and the shop does
 * not send against {units}. `$lines` = [[product, quantity], …]
 */
function capita_shop_price(array $lines, $sends, $effort_fee)
{
    $cents = 0;
    $post = false;
    foreach ($lines as list($product, $quantity)) {
        $parent = $product && $product->get_parent_id() ? wc_get_product($product->get_parent_id()) : $product;
        $one = $parent ? capita_shop_cents($parent->get_meta(CAPITA_SHOP_PRICE)) : null;
        if ($one === null || !is_int($quantity + 0) || $quantity < 1) {
            return null;
        }
        $cents += $one * $quantity;
        $post = $post || $product->needs_shipping();
    }
    if ($cents < 1 || ($post && !$sends)) {
        return null;
    }
    $cents += $post ? $effort_fee : 0;
    // The largest amount a code can ask for.
    return $cents > 999999999 ? null : array('cents' => $cents, 'delivery' => $post ? 'shipping' : 'digital');
}

/** What was bought, as 32 bytes nobody can read a product from: the ledger is public. */
function capita_shop_item(array $lines, $salt)
{
    $names = array();
    foreach ($lines as list($product, $quantity)) {
        $names[] = ($product ? $product->get_id() : 0) . 'x' . $quantity;
    }
    sort($names);
    return hash_hmac('sha256', implode(',', $names), $salt);
}

function capita_shop_lines($order)
{
    $lines = array();
    foreach ($order->get_items() as $item) {
        $lines[] = array($item->get_product(), $item->get_quantity());
    }
    return $lines;
}

/**
 * Every number asked for so far, the newest last: number => what was asked
 * for under it. A payment under an earlier one still counts, for what the
 * code said then.
 */
function capita_shop_refs($order)
{
    $refs = $order->get_meta(CAPITA_SHOP_REFS);
    return is_array($refs) ? $refs : array();
}

function capita_shop_new_ref($order, array $asked)
{
    $order->update_meta_data(CAPITA_SHOP_REFS, capita_shop_refs($order) + array(bin2hex(random_bytes(32)) => $asked));
}

/** Writes down what is asked for this order. False: it cannot be paid with the app. */
function capita_shop_ask($order, array $settings)
{
    $lines = capita_shop_lines($order);
    $price = $lines ? capita_shop_price($lines, $settings['sends'], $settings['effort_fee']) : null;
    if ($price === null || $settings['shop'] === null) {
        return false;
    }
    $asked = $price + array(
        'item'    => capita_shop_item($lines, $settings['salt']),
        'account' => $settings['shop']['account'],
        'service' => $settings['shop']['service'],
    );
    $refs = capita_shop_refs($order);
    // Something else than before: under a number of its own.
    if (!$refs || end($refs) !== $asked) {
        capita_shop_new_ref($order, $asked);
    }
    $order->save();
    return true;
}

/** The number the code of an order carries now: the one that was paid, else the newest. */
function capita_shop_ref($order)
{
    $paid = $order->get_meta(CAPITA_SHOP_PAID_REF);
    return $paid !== '' ? $paid : (string) array_key_last(capita_shop_refs($order));
}

/** The shop's name as people read it (WordPress keeps it with &amp; for &). */
function capita_shop_name()
{
    return html_entity_decode(get_bloginfo('name'), ENT_QUOTES, 'UTF-8');
}

/** The code of an order, as the app reads it (app/core/device.js `readCode`); `$ref`: under another number of it. */
function capita_shop_code($order, $shop_name, $ref = null)
{
    $ref = $ref === null ? capita_shop_ref($order) : $ref;
    $refs = capita_shop_refs($order);
    if (!isset($refs[$ref])) {
        return '';
    }
    $asked = $refs[$ref];
    $q = array(
        'a' => $asked['account'],
        'o' => $ref,
        'i' => $asked['item'],
        'c' => $asked['cents'],
        'd' => $asked['delivery'],
        'n' => function_exists('mb_substr') ? mb_substr($shop_name, 0, 60) : $shop_name,
        'r' => (string) $order->get_order_number(),
    );
    if ($asked['service'] !== '') {
        $q['s'] = $asked['service'];
    }
    return 'capita:order?' . http_build_query($q, '', '&', PHP_QUERY_RFC3986);
}

/** The same as a link that opens the web app: any camera reads it. */
function capita_shop_link($order, $shop_name, $ref = null)
{
    $code = capita_shop_code($order, $shop_name, $ref);
    return $code === '' ? '' : CAPITA_SHOP_WORDS['web'] . '?order=' . rawurlencode($code);
}

/**
 * Does something with an order that nobody else does at the same time: the
 * open page, the clock and a new checkout would otherwise overwrite each
 * other's numbers. The order is read again once the turn has come. Null: it
 * is somebody else's turn.
 */
function capita_shop_alone($order_id, callable $what)
{
    global $wpdb;
    $name = 'capita_shop_turn_' . (int) $order_id;
    // Longer than all questions to slow nodes take.
    $mine = (time() + 900) . '-' . bin2hex(random_bytes(8));
    $put = "INSERT IGNORE INTO {$wpdb->options} (option_name, option_value, autoload) VALUES (%s, %s, 'no')";
    if (!$wpdb->query($wpdb->prepare($put, $name, $mine))) {
        // Left behind by a request that was cut off.
        $held = (string) $wpdb->get_var($wpdb->prepare("SELECT option_value FROM {$wpdb->options} WHERE option_name = %s", $name));
        $take = "UPDATE {$wpdb->options} SET option_value = %s WHERE option_name = %s AND option_value = %s";
        if ((int) $held > time() || !$wpdb->query($wpdb->prepare($take, $mine, $name, $held))) {
            return null;
        }
    }
    try {
        $order = capita_shop_fresh($order_id);
        return $order ? $what($order) : null;
    } finally {
        $wpdb->query($wpdb->prepare("DELETE FROM {$wpdb->options} WHERE option_name = %s AND option_value = %s", $name, $mine));
    }
}

/** The order as the database has it, not as this request or a cache remembers it. */
function capita_shop_fresh($order_id)
{
    clean_post_cache($order_id); // where orders are kept as posts
    $cache = 'Automattic\\WooCommerce\\Caches\\OrderCache'; // where they have their own tables
    if (class_exists($cache)) {
        wc_get_container()->get($cache)->remove($order_id);
    }
    // Does nothing where the store has no such thing (WC_Data_Store::__call).
    WC_Data_Store::load('order')->clear_cached_data(array($order_id));
    $order = wc_get_order($order_id);
    if (!$order instanceof WC_Order) {
        return null;
    }
    $order->read_meta_data(true);
    return $order;
}

/**
 * Looks whether an order is paid, and does what follows. Answers "paid",
 * "wait" or "failed" (no answer, ask again later). `$nodes`: see
 * capita_shop_agree; `$salt`: of the settings. Only inside
 * capita_shop_alone.
 */
function capita_shop_check($order, array $nodes, $salt)
{
    if ($order->get_payment_method() !== CAPITA_SHOP_ID) {
        return 'wait';
    }
    if ($order->get_meta(CAPITA_SHOP_SALE) !== '') {
        return 'paid';
    }
    $refs = capita_shop_refs($order);
    if (!$refs || !$order->has_status(array('pending', 'on-hold', 'failed', 'cancelled'))) {
        return 'wait';
    }
    $newest = array_key_last($refs);
    $taken = (array) ($order->get_meta(CAPITA_SHOP_TAKEN) ?: array());
    try {
        foreach (array_reverse($refs, true) as $ref => $asked) {
            $sale = capita_shop_agree($nodes, function ($node) use ($asked, $ref) {
                return $node->paid($asked['account'], $ref);
            });
            if ($sale === null || $sale['stage'] === 'refunded') {
                continue;
            }
            if (capita_shop_differs($sale, $asked + array('order' => $ref)) === null) {
                capita_shop_paid($order, $sale, capita_shop_item(capita_shop_lines($order), $salt) === $asked['item']);
                return 'paid';
            }
            // Somebody saw the number and took it with another payment (or
            // the page was tampered with): nothing is sent for it, and the
            // buyer gets a new number.
            if (!in_array($ref, $taken, true)) {
                $taken[] = $ref;
                $order->update_meta_data(CAPITA_SHOP_TAKEN, $taken);
                if ($ref === $newest && count($refs) < 20) {
                    capita_shop_new_ref($order, $asked);
                }
                $order->save();
                $order->add_order_note(capita_shop_text('odd'));
            }
        }
    } catch (UnexpectedValueException $e) {
        return 'failed';
    }
    return 'wait';
}

/** `$as_ordered`: the order still holds what was paid for. */
function capita_shop_paid($order, array $sale, $as_ordered)
{
    $order->update_meta_data(CAPITA_SHOP_SALE, (string) $sale['number']);
    $order->update_meta_data(CAPITA_SHOP_PAID_REF, $sale['order']);
    $order->update_meta_data(CAPITA_SHOP_STAGE, $sale['stage']);
    // Saved below together with the status: a request cut off in between
    // leaves an order that is looked at again, not one that is half paid.
    if ($order->has_status('cancelled') || !$as_ordered) {
        // Paid after the shop had given up on it, or for other goods than
        // the order holds now: a person decides. (WooCommerce drops the
        // note of a status that stays the same, so it is written apart.)
        $order->update_status('on-hold');
        $order->add_order_note(capita_shop_text($as_ordered ? 'late' : 'edited'));
    } else {
        $order->payment_complete('capita-' . $sale['number']);
    }
    $order->save();
    $order->add_order_note(strtr(capita_shop_text('paid_note'), array('{amount}' => capita_shop_money($sale['cents']))));
}

/** Follows a paid order: the buyer complained, the payment ended or was given back. Only inside capita_shop_alone. */
function capita_shop_follow($order, array $nodes)
{
    $number = $order->get_meta(CAPITA_SHOP_SALE);
    $before = $order->get_meta(CAPITA_SHOP_STAGE);
    if ($number === '' || in_array($before, CAPITA_SHOP_ENDS, true)) {
        return;
    }
    try {
        $sale = capita_shop_agree($nodes, function ($node) use ($number) {
            return $node->purchase((int) $number);
        });
    } catch (UnexpectedValueException $e) {
        return;
    }
    if ($sale === null) {
        // The ledger forgets a purchase only weeks after its end, and the
        // end was not seen here: rather a node that lies behind. Believed
        // after some days, and then a person looks.
        $since = (int) $order->get_meta(CAPITA_SHOP_MISSING);
        if ($since === 0) {
            $order->update_meta_data(CAPITA_SHOP_MISSING, time());
            $order->save();
        } elseif (time() - $since > CAPITA_SHOP_MISSING_DAYS * DAY_IN_SECONDS) {
            $order->update_meta_data(CAPITA_SHOP_STAGE, 'over');
            $order->save();
            $order->add_order_note(capita_shop_text('lost_note'));
        }
        return;
    }
    if ((int) $order->get_meta(CAPITA_SHOP_MISSING) !== 0) {
        $order->update_meta_data(CAPITA_SHOP_MISSING, 0);
        $order->save();
    }
    $stage = $sale['stage'];
    if ($stage === 'waiting' && time() - $sale['bought'] > CAPITA_SHOP_REMIND_DAYS * DAY_IN_SECONDS
        && $order->get_meta(CAPITA_SHOP_REMINDED) === '') {
        $order->update_meta_data(CAPITA_SHOP_REMINDED, 'yes');
        $order->save();
        $order->add_order_note(capita_shop_text('remind'));
        wp_mail(get_option('admin_email'), strtr(capita_shop_text('remind_title'), array('{order}' => $order->get_order_number())), capita_shop_text('remind'));
    }
    if ($stage === $before) {
        return;
    }
    $order->update_meta_data(CAPITA_SHOP_STAGE, $stage);
    if ($stage === 'refunded') {
        $order->update_status('refunded'); // saves both at once
        $order->add_order_note(capita_shop_text('refunded_note'));
        return;
    }
    $order->save();
    if (in_array($stage, array('sent', 'complained', 'paid'), true)) {
        $order->add_order_note(capita_shop_text($stage === 'paid' ? 'ended_note' : $stage . '_note'));
    }
    if ($before === 'waiting') {
        capita_shop_open_downloads($order);
    }
}

/**
 * The downloads of an order open now, not when it was paid: the days they
 * can be used count from here, and the buyer gets the links by mail
 * (WooCommerce's own mail went out while they were closed).
 */
function capita_shop_open_downloads($order)
{
    if (!$order->has_downloadable_item() || !$order->is_download_permitted()) {
        return;
    }
    foreach (WC_Data_Store::load('customer-download')->get_downloads(array('order_id' => $order->get_id())) as $download) {
        $product = wc_get_product($download->get_product_id());
        $days = $product ? (int) $product->get_download_expiry() : 0;
        if ($days > 0) {
            $download->set_access_expires(time() + $days * DAY_IN_SECONDS);
            $download->save();
        }
    }
    WC()->mailer()->customer_invoice($order);
}
