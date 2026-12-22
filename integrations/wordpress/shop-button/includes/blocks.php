<?php
/**
 * The payment method in the checkout made of blocks.
 *
 * SPDX-License-Identifier: AGPL-3.0-only
 */

if (!defined('ABSPATH')) {
    exit;
}

final class Capita_Shop_Blocks extends \Automattic\WooCommerce\Blocks\Payments\Integrations\AbstractPaymentMethodType
{
    protected $name = CAPITA_SHOP_ID;

    public function initialize()
    {
        $this->settings = (array) get_option('woocommerce_' . CAPITA_SHOP_ID . '_settings', array());
    }

    public function is_active()
    {
        $s = capita_shop_settings();
        return $s['on'] && $s['shop'] !== null && (bool) $s['nodes'];
    }

    public function get_payment_method_script_handles()
    {
        wp_register_script('capita-shop-blocks', plugins_url('assets/blocks.js', __DIR__), array('wc-blocks-registry', 'wc-settings', 'wp-element'), '0.1.0', true);
        return array('capita-shop-blocks');
    }

    public function get_payment_method_data()
    {
        return array('title' => capita_shop_text('title'), 'description' => capita_shop_text('buyer'), 'supports' => array('products'));
    }
}
