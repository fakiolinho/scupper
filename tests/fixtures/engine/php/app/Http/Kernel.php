<?php

namespace App\Http;

class Kernel
{
    protected $middleware = [
        \App\Http\Middleware\Trim::class,
        // \App\Http\Middleware\Commented::class,
    ];
}
