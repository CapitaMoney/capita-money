<?php
/**
 * The payment method in WooCommerce.
 *
 * SPDX-License-Identifier: AGPL-3.0-only
 */

if (!defined('ABSPATH')) {
    exit;
}

class Capita_Shop_Gateway extends WC_Payment_Gateway
{
    public function __construct()
    {
        $this->id = CAPITA_SHOP_ID;
        $this->method_title = capita_shop_text('title');
        $this->method_description = capita_shop_text('what');
        $this->has_fields = false;
        $this->supports = array('products');
        $this->init_form_fields();
        $this->init_settings();
        $this->title = capita_shop_text('title');
        $this->description = capita_shop_text('buyer');
        add_action('woocommerce_update_options_payment_gateways_' . $this->id, array($this, 'process_admin_options'));
        add_action('woocommerce_thankyou_' . $this->id, array($this, 'page'));
        add_action('woocommerce_view_order', array($this, 'page'), 5);
    }

    public function init_form_fields()
    {
        $this->form_fields = array(
            'enabled'    => array('title' => capita_shop_text('on'), 'type' => 'checkbox', 'label' => capita_shop_text('title'), 'default' => 'no'),
            'link'       => array('title' => capita_shop_text('link'), 'type' => 'text', 'description' => capita_shop_text('link_help'), 'default' => ''),
            'nodes'      => array('title' => capita_shop_text('nodes'), 'type' => 'textarea', 'description' => capita_shop_text('nodes_help'), 'default' => ''),
            'sends'      => array('title' => capita_shop_text('sends'), 'type' => 'checkbox', 'label' => capita_shop_text('sends_help'), 'default' => 'no'),
            'effort_fee' => array('title' => capita_shop_text('fee'), 'type' => 'text', 'description' => capita_shop_text('fee_help'), 'default' => '3.00'),
        );
    }

    /** WooCommerce calls these by the names of the fields. */
    public function validate_link_field($key, $value)
    {
        if (trim((string) $value) !== '' && capita_shop_account($value) === null) {
            WC_Admin_Settings::add_error(capita_shop_text('link_wrong'));
            return $this->get_option($key);
        }
        return trim((string) $value);
    }

    public function validate_nodes_field($key, $value)
    {
        $good = capita_shop_nodes($value);
        if (count($good) !== count(preg_split('/\s+/', trim((string) $value), -1, PREG_SPLIT_NO_EMPTY))) {
            WC_Admin_Settings::add_error(capita_shop_text('nodes_wrong'));
        }
        return implode("\n", $good);
    }

    public function validate_effort_fee_field($key, $value)
    {
        $cents = capita_shop_cents($value);
        return number_format((int) $cents / 100, 2, '.', '');
    }

    /** Offered only where it can work: set up, and everything in the cart has a price. */
    public function is_available()
    {
        $s = capita_shop_settings();
        if (!$s['on'] || $s['shop'] === null || !$s['nodes']) {
            return false;
        }
        $lines = array();
        $pay = absint(get_query_var('order-pay'));
        $order = $pay ? wc_get_order($pay) : null;
        if ($order) {
            $lines = capita_shop_lines($order);
        } elseif (function_exists('WC') && WC()->cart) {
            foreach (WC()->cart->get_cart() as $line) {
                $lines[] = array($line['data'], $line['quantity']);
            }
        }
        return $lines && capita_shop_price($lines, $s['sends'], $s['effort_fee']) !== null;
    }

    public function process_payment($order_id)
    {
        $asked = capita_shop_alone($order_id, function ($order) {
            return capita_shop_ask($order, capita_shop_settings()) ? 'yes' : 'no';
        });
        if ($asked !== 'yes') {
            wc_add_notice(capita_shop_text($asked === 'no' ? 'cannot' : 'busy'), 'error');
            return array('result' => 'failure');
        }
        $order = wc_get_order($order_id);
        $order->update_status('on-hold', capita_shop_text('waiting_note'));
        if (function_exists('WC') && WC()->cart) {
            WC()->cart->empty_cart();
        }
        return array('result' => 'success', 'redirect' => $this->get_return_url($order));
    }

    /** What the buyer sees after ordering, and later under "My account". */
    public function page($order_id)
    {
        $order = wc_get_order($order_id);
        if (!$order || $order->get_payment_method() !== $this->id) {
            return;
        }
        $link = capita_shop_link($order, capita_shop_name());
        if ($link === '') {
            return;
        }
        $paid = $order->get_meta(CAPITA_SHOP_SALE) !== '';
        $ref = capita_shop_ref($order);
        $asked = capita_shop_refs($order)[$ref];
        $stage = $order->get_meta(CAPITA_SHOP_STAGE);
        if ($paid && in_array($stage, CAPITA_SHOP_ENDS, true)) {
            // Nothing is held any more, and the code would open an order
            // that is over.
            echo '<section class="capita-shop"><h2>' . esc_html(capita_shop_text('title')) . '</h2><p>'
                . esc_html(capita_shop_text($stage === 'refunded' ? 'refunded_note' : 'finished')) . '</p></section>';
            return;
        }
        echo '<section class="capita-shop"><h2>' . esc_html(capita_shop_text($paid ? 'is_paid' : 'now')) . '</h2>';
        if (!$paid && !$order->has_status(array('pending', 'on-hold'))) {
            echo '</section>';
            return;
        }
        $watch = $paid ? '' : 'data-ask="' . esc_url(add_query_arg('ref', $ref, add_query_arg('key', $order->get_order_key(), rest_url('capita-shop/v1/order/' . $order->get_id())))) . '"';
        echo '<p>' . esc_html(strtr(capita_shop_text($paid ? 'after' : 'scan'), array('{amount}' => capita_shop_money($asked['cents'])))) . '</p>'
            . capita_shop_qr($link, 220, $watch)
            . '<p><a class="button" href="' . esc_url($link) . '" target="_blank" rel="noopener">' . esc_html(capita_shop_text('open')) . '</a></p>'
            . ($paid ? '' : '<p role="status" class="capita-shop-state">' . esc_html(capita_shop_text('watching')) . '</p>')
            . '</section>';
    }
}
