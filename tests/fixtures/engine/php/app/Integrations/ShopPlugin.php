<?php

namespace App\Integrations;

// A plugin for an e-commerce platform that calls install() and uninstall() by name.
// The platform's base class is stubbed in tests/stubs, not part of this project.
class ShopPlugin extends \Shop\Engine\Controller
{
    public function install(): void
    {
    }

    public function uninstall(): void
    {
    }
}
