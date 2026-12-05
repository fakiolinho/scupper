<template>
  <div>
    <user-card :name="title" />
    {{ shout(title) }}
  </div>
</template>

<script setup lang="ts">
import UserCard from "./components/UserCard.vue";
import { shout } from "./lib/text";
const title = "hi";
</script>
