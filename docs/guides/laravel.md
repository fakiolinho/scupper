# Laravel

Scupper knows how Laravel reaches code that no `use` statement or call shows.

## Routes

All route styles count as references to the controller method:

```php
Route::get('/orders', [OrderController::class, 'index']);
Route::get('/orders', 'OrderController@index');          // with the group namespace from RouteServiceProvider
Route::resource('orders', OrderController::class);       // index, create, store, show, edit, update, destroy
Route::controller(OrderController::class)->group(...);
Route::post('/pay', PayController::class);              // invokable: __invoke
```

A controller method with no route is **tier B**: "a controller with no route: check it isn't registered elsewhere".

## Conventions

These are framework-called and never reported:

- `boot*` and `initialize*` methods (Eloquent calls them for traits);
- `scope*` query scopes, and `get*Attribute`/`set*Attribute` accessors and mutators;
- properties Laravel reads by name: `$casts`, `$fillable`, `$hidden`, `$with`, `$table`, `$signature`, `$redirectTo` and others;
- methods Laravel calls by convention, such as `handle`, `register`, `boot`, `schedule`, `up`/`down` and `definition`.

Public properties of mailables, notifications and components become Blade variables, so they're also searched as `$name` in `*.blade.php`.

## Relationships

An Eloquent relationship with no references is **tier B**: relationships can be loaded by name from a request (`?include=items`) or serialised for a front end in another repository.

## `vendor/`

With `vendor/` installed, a member that any package names counts as used. That catches framework hooks and package options such as auditing or revision properties. Without `vendor/`, those can show up as tier A, so install dependencies before scanning a PHP project if you can.

## Verification

Checks run on the project's own PHP version (from the locked Laravel version). `artisan-boot` and `artisan-routes` are separate checks, because an application whose routes need secrets (a service with a required API key) still proves it boots.

Test suites that use MySQL or PostgreSQL get a fresh database container for every run (MySQL 8, or Postgres 16 with pgvector), reachable under the host names your `phpunit.xml` and env files use. Tests are compared one by one, so a few tests that fail without production secrets don't stop the rest from counting; see [Verification](../concepts/verification.md).
