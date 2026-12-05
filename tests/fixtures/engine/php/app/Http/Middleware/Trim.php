<?php

namespace App\Http\Middleware;

class Trim
{
    public function handle($request, $next)
    {
        return $next($request);
    }

    public function unusedHelper()
    {
    }
}
