<?php
/**
 * Plugin Name:       Kudos button
 * Description:       A kudos button and badge for your site: visitors who like your work thank you with kudos.
 * Version:           0.1.0
 * Requires at least: 6.0
 * Requires PHP:      7.4
 * License:           AGPL-3.0-only
 * License URI:       https://www.gnu.org/licenses/agpl-3.0.html
 * Text Domain:       kudos-button
 *
 * SPDX-License-Identifier: AGPL-3.0-only
 * Rule 38 and 45, task 2.38: the owner of a site pastes the kudos link from
 * the app (Settings → Your kudos button); the plugin shows it as a button
 * ([kudos_button]), a badge ([kudos_badge]) or a sidebar widget. Kudos are
 * thanks, never a sale. The plugin stores the link only and sends nothing
 * anywhere: the visitor's own app does the giving.
 */

if (!defined('ABSPATH')) {
    exit;
}

// The names, set here and nowhere else (the app's core/words.js; rule 34).
const KUDOS_BUTTON_WORDS = array(
    'app'   => 'SysTr',
    'units' => 'Givens',
    'web'   => 'https://systr.app/',
);
const KUDOS_BUTTON_OPTION = 'kudos_button_link';

/** The texts, English and German (rule 25); {app} and {units} are filled in. */
function kudos_button_text($key)
{
    static $texts = array(
        'en' => array(
            'button'      => 'Give kudos',
            'badge'       => 'We accept kudos',
            'badge_sub'   => 'in {units} with {app}',
            'title'       => 'Kudos button',
            'field'       => 'Your kudos link',
            'help'        => 'In {app}: Settings → “Your kudos button” → “Copy the link”. Paste it here.',
            'invalid'     => 'That is not a kudos link from {app}. Copy it again in the app.',
            'usage'       => 'Put [kudos_button] or [kudos_badge] on a page or post, or add the widget “Kudos button” to a sidebar.',
            'what'        => 'Visitors who like your work give you kudos in {units}. Kudos are thanks, not payment for something sold.',
            'no_link'     => 'The kudos button shows once its link is set: Settings → Kudos button.',
            'widget_desc' => 'A kudos button, with the badge if you like.',
            'with_badge'  => 'Show the badge',
        ),
        'de' => array(
            'button'      => 'Kudos geben',
            'badge'       => 'Wir nehmen Kudos an',
            'badge_sub'   => 'in {units} mit {app}',
            'title'       => 'Kudos-Button',
            'field'       => 'Ihr Kudos-Link',
            'help'        => 'In {app}: Settings → „Your kudos button“ → „Copy the link“. Fügen Sie den Link hier ein.',
            'invalid'     => 'Das ist kein Kudos-Link aus {app}. Bitte kopieren Sie ihn in der App neu.',
            'usage'       => 'Setzen Sie [kudos_button] oder [kudos_badge] auf eine Seite oder in einen Beitrag, oder ziehen Sie das Widget „Kudos-Button“ in eine Seitenleiste.',
            'what'        => 'Wer Ihre Arbeit mag, gibt Ihnen Kudos in {units}. Kudos sind ein Dank, keine Bezahlung für etwas Verkauftes.',
            'no_link'     => 'Der Kudos-Button erscheint, sobald sein Link eingetragen ist: Einstellungen → Kudos-Button.',
            'widget_desc' => 'Ein Kudos-Button, auf Wunsch mit Plakette.',
            'with_badge'  => 'Plakette zeigen',
        ),
    );
    $lang = strpos(determine_locale(), 'de') === 0 ? 'de' : 'en';
    return strtr($texts[$lang][$key], array('{app}' => KUDOS_BUTTON_WORDS['app'], '{units}' => KUDOS_BUTTON_WORDS['units']));
}

/** A kudos link from the app, cleaned – or '' if it is none. */
function kudos_button_clean_link($link)
{
    $link = trim((string) $link);
    $start = KUDOS_BUTTON_WORDS['web'] . '?give=';
    if (strpos($link, $start) !== 0 || strlen($link) > 2000) {
        return '';
    }
    $code = rawurldecode(substr($link, strlen($start)));
    if (!preg_match('/^capita:pay\?a=[0-9a-f]{64}(&|$)/', $code)) {
        return '';
    }
    return $start . rawurlencode($code);
}

function kudos_button_link()
{
    return kudos_button_clean_link(get_option(KUDOS_BUTTON_OPTION, ''));
}

/** The round mark: the app's first letter in a circle. */
function kudos_button_mark()
{
    $initial = esc_html(substr(KUDOS_BUTTON_WORDS['app'], 0, 1));
    return '<svg class="kudos-button-mark" width="28" height="28" viewBox="0 0 28 28" aria-hidden="true" focusable="false">'
        . '<circle cx="14" cy="14" r="13" fill="#1d2733"/>'
        . '<text x="14" y="19" text-anchor="middle" font-family="Georgia, serif" font-size="15" font-weight="600" fill="#fff">' . $initial . '</text>'
        . '</svg>';
}

function kudos_button_html($with_badge)
{
    $link = kudos_button_link();
    if ($link === '') {
        return current_user_can('manage_options') ? '<p class="kudos-button-missing">' . esc_html(kudos_button_text('no_link')) . '</p>' : '';
    }
    $html = '<a class="kudos-button" href="' . esc_url($link) . '" target="_blank" rel="noopener">'
        . kudos_button_mark() . '<span>' . esc_html(kudos_button_text('button')) . '</span></a>';
    if ($with_badge) {
        $html = '<span class="kudos-badge">' . $html
            . '<span class="kudos-badge-text"><strong>' . esc_html(kudos_button_text('badge')) . '</strong> '
            . esc_html(kudos_button_text('badge_sub')) . '</span></span>';
    }
    return $html;
}

add_shortcode('kudos_button', function () {
    return kudos_button_html(false);
});
add_shortcode('kudos_badge', function () {
    return kudos_button_html(true);
});

add_action('wp_head', function () {
    echo '<style id="kudos-button-css">'
        . '.kudos-button{display:inline-flex;align-items:center;gap:.5em;padding:.45em 1em .45em .45em;border:1px solid #1d2733;border-radius:999px;'
        . 'color:#1d2733;background:#fff;text-decoration:none;font-weight:600;line-height:1.2}'
        . '.kudos-button:hover,.kudos-button:focus{background:#1d2733;color:#fff}'
        . '.kudos-badge{display:inline-flex;align-items:center;gap:.75em;flex-wrap:wrap}'
        . '.kudos-badge-text{font-size:.9em}'
        . '</style>';
});

// The settings page: one field, the link.
add_action('admin_init', function () {
    register_setting('kudos_button', KUDOS_BUTTON_OPTION, array(
        'type'              => 'string',
        'default'           => '',
        'sanitize_callback' => function ($value) {
            $clean = kudos_button_clean_link($value);
            if ($clean === '' && trim((string) $value) !== '') {
                add_settings_error(KUDOS_BUTTON_OPTION, 'invalid', kudos_button_text('invalid'));
                return get_option(KUDOS_BUTTON_OPTION, '');
            }
            return $clean;
        },
    ));
});

add_action('admin_menu', function () {
    add_options_page(kudos_button_text('title'), kudos_button_text('title'), 'manage_options', 'kudos-button', 'kudos_button_settings_page');
});

function kudos_button_settings_page()
{
    if (!current_user_can('manage_options')) {
        return;
    }
    echo '<div class="wrap"><h1>' . esc_html(kudos_button_text('title')) . '</h1>';
    echo '<p>' . esc_html(kudos_button_text('what')) . '</p>';
    settings_errors(KUDOS_BUTTON_OPTION);
    echo '<form method="post" action="options.php">';
    settings_fields('kudos_button');
    echo '<p><label for="kudos-button-link"><strong>' . esc_html(kudos_button_text('field')) . '</strong></label><br>'
        . '<input type="url" class="large-text code" id="kudos-button-link" name="' . esc_attr(KUDOS_BUTTON_OPTION) . '" value="'
        . esc_attr(get_option(KUDOS_BUTTON_OPTION, '')) . '"></p>';
    echo '<p class="description">' . esc_html(kudos_button_text('help')) . '</p>';
    submit_button();
    echo '</form>';
    echo '<p>' . esc_html(kudos_button_text('usage')) . '</p>';
    if (kudos_button_link() !== '') {
        echo '<p>' . kudos_button_html(true) . '</p>';
    }
    echo '</div>';
}

// The sidebar widget.
class Kudos_Button_Widget extends WP_Widget
{
    public function __construct()
    {
        parent::__construct('kudos_button', kudos_button_text('title'), array('description' => kudos_button_text('widget_desc')));
    }

    public function widget($args, $instance)
    {
        $html = kudos_button_html(!empty($instance['badge']));
        if ($html === '') {
            return;
        }
        echo $args['before_widget'] . $html . $args['after_widget'];
    }

    public function form($instance)
    {
        $id = $this->get_field_id('badge');
        echo '<p><input type="checkbox" id="' . esc_attr($id) . '" name="' . esc_attr($this->get_field_name('badge')) . '" value="1"'
            . checked(!empty($instance['badge']), true, false) . '> <label for="' . esc_attr($id) . '">'
            . esc_html(kudos_button_text('with_badge')) . '</label></p>';
        return '';
    }

    public function update($new_instance, $old_instance)
    {
        return array('badge' => empty($new_instance['badge']) ? 0 : 1);
    }
}

add_action('widgets_init', function () {
    register_widget('Kudos_Button_Widget');
});
