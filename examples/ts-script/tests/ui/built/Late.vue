<script setup lang="ts">
defineProps<{ name: string }>();
defineEmits<{ pick: [] }>();
defineExpose({ late: true });
</script>

<template>
  <Row><Button @click="$emit('pick')">late {{ name }}</Button><slot /></Row>
</template>
