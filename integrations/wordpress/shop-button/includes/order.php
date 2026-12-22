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

// Kept with an order: every number asked for so far (the newest is on the
// page), what is asked, the purchase that paid, where that one stood last.
const CAPITA_SHOP_REFS = '_capita_refs';
const CAPITA_SHOP_ASKED = '_capita_asked';
const CAPITA_SHOP_SALE = '_capita_sale';
const CAPITA_SHOP_STAGE = '_capita_stage';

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
        $names[] = $product->get_id() . 'x' . $quantity;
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

/** A new number for this order; earlier ones stay known, a payment under them still counts. */
function capita_shop_new_ref($order)
{
    $refs = (array) ($order->get_meta(CAPITA_SHOP_REFS) ?: array());
    $refs[] = bin2hex(random_bytes(32));
    $order->update_meta_data(CAPITA_SHOP_REFS, $refs);
    return end($refs);
}

/** Writes down what is asked for this order. False: it cannot be paid with the app. */
function capita_shop_ask($order, array $settings)
{
    $lines = capita_shop_lines($order);
    $price = $lines ? capita_shop_price($lines, $settings['sends'], $settings['effort_fee']) : null;
    if ($price === null || $settings['shop'] === null) {
        return false;
    }
    $order->update_meta_data(CAPITA_SHOP_ASKED, $price + array(
        'item'    => capita_shop_item($lines, $settings['salt']),
        'account' => $settings['shop']['account'],
        'service' => $settings['shop']['service'],
    ));
    if (!$order->get_meta(CAPITA_SHOP_REFS)) {
        capita_shop_new_ref($order);
    }
    $order->save();
    return true;
}

/** The code of an order, as the app reads it (app/core/device.js `readCode`). */
function capita_shop_code($order, $shop_name)
{
    $asked = $order->get_meta(CAPITA_SHOP_ASKED);
    $refs = (array) $order->get_meta(CAPITA_SHOP_REFS);
    if (!$asked || !$refs) {
        return '';
    }
    $q = array(
        'a' => $asked['account'],
        'o' => end($refs),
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
function capita_shop_link($order, $shop_name)
{
    $code = capita_shop_code($order, $shop_name);
    return $code === '' ? '' : CAPITA_SHOP_WORDS['web'] . '?order=' . rawurlencode($code);
}

/**
 * Looks whether an order is paid, and does what follows. Answers "paid",
 * "wait" or "failed" (no answer, ask again later). `$nodes`: see
 * capita_shop_agree.
 */
function capita_shop_check($order, array $nodes)
{
    if ($order->get_payment_method() !== CAPITA_SHOP_ID) {
        return 'wait';
    }
    if ($order->get_meta(CAPITA_SHOP_SALE) !== '') {
        return 'paid';
    }
    $asked = $order->get_meta(CAPITA_SHOP_ASKED);
    $refs = (array) ($order->get_meta(CAPITA_SHOP_REFS) ?: array());
    if (!$asked || !$refs || !$order->has_status(array('pending', 'on-hold', 'failed', 'cancelled'))) {
        return 'wait';
    }
    try {
        foreach (array_reverse($refs) as $ref) {
            $sale = capita_shop_agree($nodes, function ($node) use ($asked, $ref) {
                return $node->paid($asked['account'], $ref);
            });
            if ($sale === null || $sale['stage'] === 'refunded') {
                continue;
            }
            $differs = capita_shop_differs($sale, $asked + array('order' => $ref));
            if ($differs === null) {
                capita_shop_paid($order, $sale);
                return 'paid';
            }
            // Somebody saw the number and took it with another payment (or
            // the page was tampered with): nothing is sent for it, and the
            // buyer gets a new number.
            if ($ref === end($refs) && count($refs) < 20) {
                capita_shop_new_ref($order);
                $order->save();
                $order->add_order_note(capita_shop_text('odd'));
            }
        }
    } catch (UnexpectedValueException $e) {
        return 'failed';
    }
    return 'wait';
}

function capita_shop_paid($order, array $sale)
{
    $order->update_meta_data(CAPITA_SHOP_SALE, (string) $sale['number']);
    $order->update_meta_data(CAPITA_SHOP_STAGE, $sale['stage']);
    $order->save();
    $order->add_order_note(strtr(capita_shop_text('paid_note'), array('{amount}' => capita_shop_money($sale['cents']))));
    if ($order->has_status('cancelled')) {
        // Paid after the shop had given up on it: a person decides.
        $order->update_status('on-hold', capita_shop_text('late'));
        return;
    }
    $order->payment_complete('capita-' . $sale['number']);
}

/** Follows a paid order: the buyer complained, the payment ended or was given back. */
function capita_shop_follow($order, array $nodes)
{
    $number = $order->get_meta(CAPITA_SHOP_SALE);
    $before = $order->get_meta(CAPITA_SHOP_STAGE);
    if ($number === '' || in_array($before, array('paid', 'refunded', 'over'), true)) {
        return;
    }
    try {
        $sale = capita_shop_agree($nodes, function ($node) use ($number) {
            return $node->purchase((int) $number);
        });
    } catch (UnexpectedValueException $e) {
        return;
    }
    // The ledger forgets a purchase some weeks after it ended.
    $stage = $sale === null ? 'over' : $sale['stage'];
    if ($stage === $before) {
        return;
    }
    $order->update_meta_data(CAPITA_SHOP_STAGE, $stage);
    $order->save();
    if ($stage === 'refunded') {
        $order->update_status('refunded', capita_shop_text('refunded_note'));
    } elseif (in_array($stage, array('sent', 'complained', 'paid'), true)) {
        $order->add_order_note(capita_shop_text($stage === 'paid' ? 'ended_note' : $stage . '_note'));
    }
}
